//! What every C function does around its own work.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind, set_hook, take_hook};
use std::sync::Once;
use std::sync::atomic::Ordering;

use crate::error::{FactsError, FactsErrorCode, Failure};
use crate::handles::EngineHandle;

thread_local! {
    static IN_CALL: Cell<bool> = const { Cell::new(false) };
    static PANIC_REPORT: Cell<String> = const { Cell::new(String::new()) };
}

static HOOK: Once = Once::new();

/// Runs `body` and returns its code. Only a failure writes to `error`. Without an `error` nothing
/// runs, so that the mistake shows on the first call.
pub(crate) fn call(
    error: Option<&mut MaybeUninit<FactsError>>,
    body: impl FnOnce() -> Result<(), Failure>,
) -> FactsErrorCode {
    let Some(error) = error else {
        return FactsErrorCode::FactsErrorInvalidArgument;
    };
    match catch(body) {
        Ok(()) => FactsErrorCode::FactsOk,
        Err(failure) => {
            let code = failure.code;
            error.write(failure.into());
            code
        }
    }
}

/// Runs a small getter or setter that returns only a code, with no `FactsError` out parameter.
pub(crate) fn call_code(body: impl FnOnce() -> Result<(), Failure>) -> FactsErrorCode {
    match catch(body) {
        Ok(()) => FactsErrorCode::FactsOk,
        Err(failure) => failure.code,
    }
}

/// Runs `body` for `engine`, rejecting poisoned engines and poisoning `engine` if `body` panics.
pub(crate) fn call_engine<T>(
    engine: &EngineHandle,
    body: impl FnOnce() -> Result<T, Failure>,
) -> Result<T, Failure> {
    engine.check_not_poisoned()?;
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(payload) => {
            engine.poisoned.store(true, Ordering::Release);
            resume_unwind(payload);
        }
    }
}

/// Turns a panic into a failure, since it must not reach the host.
pub(crate) fn catch<T>(body: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    HOOK.call_once(install_hook);
    let outer = IN_CALL.replace(true);
    let result = catch_unwind(AssertUnwindSafe(body));
    IN_CALL.set(outer);
    result.unwrap_or_else(|_payload| Err(Failure::internal(PANIC_REPORT.take())))
}

/// Only the hook knows where a panic happened. Panics outside a call are left alone.
fn install_hook() {
    let previous = take_hook();
    set_hook(Box::new(move |info| {
        if IN_CALL.get() {
            PANIC_REPORT.set(info.to_string());
        } else {
            previous(info);
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::FACTS_DETAIL_SIZE;

    fn fail(body: impl FnOnce() -> Result<(), Failure>) -> FactsError {
        let mut error = MaybeUninit::uninit();
        let code = call(Some(&mut error), body);
        assert_eq!(code, FactsErrorCode::FactsErrorInternal);
        // SAFETY: a call that fails sets the error.
        unsafe { error.assume_init() }
    }

    fn detail(error: &FactsError) -> String {
        let bytes = error.detail[..error.detail_length]
            .iter()
            // SAFETY: the bytes before `detail_length` are set.
            .map(|byte| unsafe { byte.assume_init() })
            .collect();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn success_leaves_the_error_alone() {
        let mut error = MaybeUninit::new(fail(|| Err(Failure::internal("old".into()))));
        let code = call(Some(&mut error), || Ok(()));
        assert_eq!(code, FactsErrorCode::FactsOk);
        // SAFETY: it was set from the start.
        assert_eq!(detail(&unsafe { error.assume_init() }), "old");
    }

    #[test]
    fn without_an_error_nothing_runs() {
        let code = call(None, || panic!("must not run"));
        assert_eq!(code, FactsErrorCode::FactsErrorInvalidArgument);
    }

    #[test]
    fn a_panic_becomes_an_internal_error_with_its_place() {
        let error = fail(|| panic!("broken"));
        let detail = detail(&error);
        assert!(detail.contains("guard.rs"), "{detail}");
        assert!(detail.contains("broken"), "{detail}");
    }

    #[test]
    fn a_long_detail_is_cut_between_characters() {
        let text = format!("a{}", "ț".repeat(FACTS_DETAIL_SIZE));
        let error = fail(|| Err(Failure::internal(text.clone())));
        let detail = detail(&error);
        assert_eq!(detail.len(), FACTS_DETAIL_SIZE - 1);
        assert!(text.starts_with(&detail));
    }
}
