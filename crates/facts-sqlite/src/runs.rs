//! The tables of runs, attempts and what they read. A job has no table: it is a rule and the id of
//! its anchor fact, or of its partition.

use facts_core::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, DatabaseError, FailureKind, InputId, JobId,
    MadeBy, NewAttempts, NewRerunRequest, Observation, PartitionId, RerunRequest, Rule, RuleId,
    RunEnding, RunId, Schema, StoredAttempt, StoredJob, StoredRun, Timestamp, VersionId,
};
use rusqlite::{Connection, params};

use crate::columns::{Columns, execute, query, read_rows};
use crate::counting::{Joined, check_maker, is_current, join_condition};
use crate::error::{damaged, map_sqlite_error};
use crate::schema_sql::{kind_facts_table, kind_versions_table};

const RUN_FINISHED: i64 = 1;
const RUN_CANCELLED: i64 = 2;
const RUN_INTERRUPTED: i64 = 3;

const ATTEMPT_ACCEPTED: i64 = 1;
const ATTEMPT_FAILED: i64 = 2;
const ATTEMPT_CANCELLED: i64 = 3;
const ATTEMPT_REJECTED: i64 = 4;
const ATTEMPT_INTERRUPTED: i64 = 5;

pub(crate) fn insert_run(
    conn: &Connection,
    run: RunId,
    partition: PartitionId,
    started_at: Timestamp,
) -> Result<(), DatabaseError> {
    execute(
        conn,
        "INSERT INTO facts_runs (run_id, partition_id, started_at) VALUES (?1, ?2, ?3)",
        params![run.0, partition.0, started_at.0],
    )
}

pub(crate) fn end_run(
    conn: &Connection,
    run: RunId,
    ending: RunEnding,
    ended_at: Option<Timestamp>,
) -> Result<(), DatabaseError> {
    let ending = match ending {
        RunEnding::Finished => RUN_FINISHED,
        RunEnding::Cancelled => RUN_CANCELLED,
        RunEnding::Interrupted => RUN_INTERRUPTED,
    };
    let updated = conn
        .execute(
            "UPDATE facts_runs SET ended_at = ?2, ending = ?3 WHERE run_id = ?1 AND ending IS NULL",
            params![run.0, ended_at.map(|at| at.0), ending],
        )
        .map_err(map_sqlite_error)?;
    require_one(updated, "run", run.0)
}

pub(crate) fn find_run(conn: &Connection, run: RunId) -> Result<Option<StoredRun>, DatabaseError> {
    let mut found = query(
        conn,
        "SELECT partition_id, ending FROM facts_runs WHERE run_id = ?1",
        params![run.0],
        |mut columns| {
            Ok(StoredRun {
                partition: PartitionId(columns.integer("partition_id")?),
                ending: match columns.optional_integer("ending")? {
                    None => None,
                    Some(RUN_FINISHED) => Some(RunEnding::Finished),
                    Some(RUN_CANCELLED) => Some(RunEnding::Cancelled),
                    Some(RUN_INTERRUPTED) => Some(RunEnding::Interrupted),
                    Some(other) => {
                        return Err(damaged(format!("run {} has invalid ending {other}", run.0)));
                    }
                },
            })
        },
    )?;
    Ok(found.pop())
}

pub(crate) fn find_open_run(
    conn: &Connection,
    partition: PartitionId,
) -> Result<Option<RunId>, DatabaseError> {
    let found = query(
        conn,
        "SELECT run_id FROM facts_runs WHERE partition_id = ?1 AND ending IS NULL",
        params![partition.0],
        |mut columns| Ok(RunId(columns.integer("run_id")?)),
    )?;
    match *found {
        [] => Ok(None),
        [run] => Ok(Some(run)),
        _ => Err(damaged(format!(
            "partition {} has several open runs",
            partition.0
        ))),
    }
}

pub(crate) fn read_jobs(
    conn: &Connection,
    partition: PartitionId,
    schema: &Schema,
    rule_id: RuleId,
    rule: &Rule,
    anchors: Option<&[AnchorId]>,
) -> Result<Vec<StoredJob>, DatabaseError> {
    let sql = select_jobs(schema, rule)?;
    let input = rule.anchor().map_or(0, |(input, _)| input.0);
    let read_job = |columns: Columns<'_>| {
        let job = read_job(columns)?;
        if let (Some((_, input)), Some(made_by)) = (rule.anchor(), job.anchor_made_by) {
            check_maker(schema, input.kind, job.anchor.0, made_by.rule)?;
        }
        Ok(job)
    };
    let statement = |condition: &str| {
        conn.prepare(&format!("{sql}{condition}"))
            .map_err(map_sqlite_error)
    };
    let jobs = match anchors {
        None => read_rows(
            &mut statement(" ORDER BY j.anchor_id ASC")?,
            params![partition.0, rule_id.0, input],
            read_job,
        )?,
        Some(anchors) => {
            let mut statement = statement(" AND j.anchor_id = ?4")?;
            let mut jobs = Vec::with_capacity(anchors.len());
            for anchor in anchors {
                jobs.extend(read_rows(
                    &mut statement,
                    params![partition.0, rule_id.0, input, anchor.0],
                    read_job,
                )?);
            }
            jobs
        }
    };
    // Several observations of one attempt give the same job several times in a row.
    for (job, next) in jobs.iter().zip(jobs.iter().skip(1)) {
        if job.anchor == next.anchor {
            return Err(damaged(format!(
                "an attempt on fact {} has several observations of its anchor",
                job.anchor.0
            )));
        }
    }
    Ok(jobs)
}

/// Selects the jobs in partition `?1` of rule `?2`, whose anchor is input `?3`.
fn select_jobs(schema: &Schema, rule: &Rule) -> Result<String, DatabaseError> {
    let anchors = match rule.anchor() {
        // An anchor fact without a valid version stays, so that reading it reports damage.
        Some((_, input)) => format!(
            "SELECT f.fact_id AS anchor_id, v.retracted IS NOT 0 AS is_damaged, v.version_id,
                    v.attempt_id, v.made_by_rule, v.made_by_anchor_id
             FROM {} f
             LEFT JOIN {} v ON {}
             WHERE f.partition_id = ?1 AND {}",
            kind_facts_table(input.kind),
            kind_versions_table(input.kind),
            join_condition(schema, input.kind, Joined::Counted)?,
            is_current(schema, input.kind)
        ),
        None => "SELECT ?1 AS anchor_id, 0 AS is_damaged, NULL AS version_id, NULL AS attempt_id,
                        NULL AS made_by_rule, NULL AS made_by_anchor_id"
            .to_owned(),
    };
    // Only the latest request matters: an attempt that answers it answers the earlier ones too.
    Ok(format!(
        "SELECT j.anchor_id, j.is_damaged, j.version_id,
                j.attempt_id, j.made_by_rule, j.made_by_anchor_id,
                m.run_id, a.attempt_id, a.run_id, a.implementation_version, a.ending,
                o.version_id, o.projection, r.request_id IS NOT NULL, r.latest_attempt_id
         FROM ({anchors}) j
         LEFT JOIN facts_attempts m ON m.attempt_id = j.attempt_id
         LEFT JOIN facts_attempts a ON a.attempt_id = (
             SELECT MAX(latest.attempt_id) FROM facts_attempts latest
             WHERE latest.rule_position = ?2 AND latest.anchor_id = j.anchor_id
         )
         LEFT JOIN facts_observations o ON o.attempt_id = a.attempt_id AND o.input_position = ?3
         LEFT JOIN facts_rerun_requests r ON r.request_id = (
             SELECT MAX(latest.request_id) FROM facts_rerun_requests latest
             WHERE latest.rule_position = ?2 AND latest.anchor_id = j.anchor_id
         ) AND NOT EXISTS (
             SELECT 1 FROM facts_attempts later
             WHERE later.rule_position = ?2 AND later.anchor_id = j.anchor_id
                 AND later.attempt_id > IFNULL(r.latest_attempt_id, 0)
                 AND later.ending = {ATTEMPT_ACCEPTED}
         )
         WHERE TRUE"
    ))
}

fn read_job(mut columns: Columns<'_>) -> Result<StoredJob, DatabaseError> {
    let anchor = AnchorId(columns.integer("anchor_id")?);
    if columns.integer("is_damaged")? != 0 {
        return Err(damaged(format!(
            "the current version of fact {} is missing or has an invalid retracted flag",
            anchor.0
        )));
    }
    let anchor_version = columns.optional_integer("version_id")?.map(VersionId);
    let anchor_made_by = read_made_by(&mut columns)?.map(|made_by| made_by.job);
    let anchor_made_in = columns.optional_integer("run_id")?.map(RunId);
    if anchor_made_by.is_some() != anchor_made_in.is_some() {
        return Err(damaged(format!(
            "the attempt that output fact {} is missing",
            anchor.0
        )));
    }
    let attempt = columns.optional_integer("attempt_id")?;
    let run = columns.optional_integer("run_id")?;
    let implementation_version = columns.optional_integer("implementation_version")?;
    let ending = columns.optional_integer("ending")?;
    let observed = match (
        columns.optional_integer("version_id")?,
        columns.optional_hash("projection")?,
    ) {
        (Some(version), Some(projection)) => Some(Observation {
            version: VersionId(version),
            projection,
        }),
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => {
            return Err(damaged("an observation has no version or projection"));
        }
    };
    let latest_attempt = match (attempt, run, implementation_version) {
        (Some(attempt), Some(run), Some(version)) => Some(StoredAttempt {
            attempt: AttemptId(attempt),
            run: RunId(run),
            implementation_version: u32::try_from(version).map_err(|err| {
                damaged(format!(
                    "an attempt has invalid implementation_version {version}: {err}"
                ))
            })?,
            observed,
            accepted: is_accepted(ending)?,
        }),
        (None, None, None) => None,
        _ => {
            return Err(damaged("an attempt has no run or implementation version"));
        }
    };
    if latest_attempt.is_some_and(|_| observed.is_some() != anchor_version.is_some()) {
        return Err(damaged(format!(
            "the latest attempt on anchor {} has a missing or unexpected observation",
            anchor.0
        )));
    }
    let has_request = columns.integer("request_id IS NOT NULL")? != 0;
    let after = columns.optional_integer("latest_attempt_id")?;
    Ok(StoredJob {
        anchor,
        anchor_version,
        anchor_made_by,
        anchor_made_in,
        latest_attempt,
        rerun_request: has_request.then(|| RerunRequest {
            after: after.map(AttemptId),
        }),
    })
}

fn is_accepted(ending: Option<i64>) -> Result<bool, DatabaseError> {
    match ending {
        Some(ATTEMPT_ACCEPTED) => Ok(true),
        None
        | Some(ATTEMPT_FAILED | ATTEMPT_CANCELLED | ATTEMPT_REJECTED | ATTEMPT_INTERRUPTED) => {
            Ok(false)
        }
        Some(other) => Err(damaged(format!("an attempt has invalid ending {other}"))),
    }
}

/// Reads the columns `attempt_id`, `made_by_rule` and `made_by_anchor_id` of a version.
pub(crate) fn read_made_by(columns: &mut Columns<'_>) -> Result<Option<MadeBy>, DatabaseError> {
    let attempt = columns.optional_integer("attempt_id")?;
    let rule = columns.optional_integer("made_by_rule")?;
    let anchor = columns.optional_integer("made_by_anchor_id")?;
    match (attempt, rule, anchor) {
        (None, None, None) => Ok(None),
        (Some(attempt), Some(rule), Some(anchor)) => Ok(Some(MadeBy {
            attempt: AttemptId(attempt),
            job: JobId {
                rule: RuleId(u32::try_from(rule).map_err(|err| {
                    damaged(format!("a version has invalid made_by_rule {rule}: {err}"))
                })?),
                anchor: AnchorId(anchor),
            },
        })),
        _ => Err(damaged("some columns of a version's job are NULL")),
    }
}

/// `anchor` is the input that the observations in `attempts` are of.
pub(crate) fn insert_attempts(
    conn: &Connection,
    attempts: &NewAttempts<'_>,
    anchor: Option<InputId>,
) -> Result<(), DatabaseError> {
    let mut insert_attempt = conn
        .prepare(
            "INSERT INTO facts_attempts
             (attempt_id, run_id, rule_position, anchor_id, implementation_version, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .map_err(map_sqlite_error)?;
    let mut insert_observation = conn
        .prepare(
            "INSERT INTO facts_observations (attempt_id, input_position, version_id, projection)
             VALUES (?1, ?2, ?3, ?4)",
        )
        .map_err(map_sqlite_error)?;
    for attempt in attempts.attempts {
        insert_attempt
            .execute(params![
                attempt.attempt.0,
                attempts.run.0,
                attempts.rule.0,
                attempt.anchor.0,
                attempts.implementation_version,
                attempts.started_at.0
            ])
            .map_err(map_sqlite_error)?;
        if let (Some(input), Some(observed)) = (anchor, attempt.observed) {
            insert_observation
                .execute(params![
                    attempt.attempt.0,
                    input.0,
                    observed.version.0,
                    observed.projection.0
                ])
                .map_err(map_sqlite_error)?;
        }
    }
    Ok(())
}

pub(crate) fn insert_rerun_requests(
    conn: &Connection,
    requests: &[NewRerunRequest<'_>],
) -> Result<(), DatabaseError> {
    let mut statement = conn
        .prepare(
            "INSERT INTO facts_rerun_requests
             (rule_position, anchor_id, latest_attempt_id, note, requested_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .map_err(map_sqlite_error)?;
    for request in requests {
        statement
            .execute(params![
                request.job.rule.0,
                request.job.anchor.0,
                request.after.map(|attempt| attempt.0),
                request.note,
                request.requested_at.0
            ])
            .map_err(map_sqlite_error)?;
    }
    Ok(())
}

pub(crate) fn open_attempts(
    conn: &Connection,
    run: RunId,
) -> Result<Vec<AttemptId>, DatabaseError> {
    query(
        conn,
        "SELECT attempt_id FROM facts_attempts
         WHERE run_id = ?1 AND ending IS NULL
         ORDER BY attempt_id ASC",
        params![run.0],
        |mut columns| Ok(AttemptId(columns.integer("attempt_id")?)),
    )
}

pub(crate) fn end_attempts(
    conn: &Connection,
    attempts: &[(AttemptId, AttemptEnding)],
    ended_at: Option<Timestamp>,
) -> Result<(), DatabaseError> {
    let mut statement = conn
        .prepare(
            "UPDATE facts_attempts
             SET ended_at = ?2, ending = ?3, error_kind = ?4, error_message = ?5, error_details = ?6
             WHERE attempt_id = ?1 AND ending IS NULL",
        )
        .map_err(map_sqlite_error)?;
    for (attempt, ending) in attempts {
        let (code, failure) = match ending {
            AttemptEnding::Accepted => (ATTEMPT_ACCEPTED, None),
            AttemptEnding::Rejected => (ATTEMPT_REJECTED, None),
            AttemptEnding::Failed(failure) => (ATTEMPT_FAILED, Some(failure)),
            AttemptEnding::Cancelled => (ATTEMPT_CANCELLED, None),
            AttemptEnding::Interrupted => (ATTEMPT_INTERRUPTED, None),
        };
        let updated = statement
            .execute(params![
                attempt.0,
                ended_at.map(|at| at.0),
                code,
                failure.map(|failure| encode_failure_kind(failure.kind)),
                failure.map(|failure: &AttemptFailure| failure.message.as_str()),
                failure
                    .map(|failure| failure.details.as_str())
                    .filter(|details| !details.is_empty())
            ])
            .map_err(map_sqlite_error)?;
        require_one(updated, "attempt", attempt.0)?;
    }
    Ok(())
}

fn encode_failure_kind(kind: FailureKind) -> i64 {
    match kind {
        FailureKind::Host => 1,
        FailureKind::NoResult => 2,
    }
}

fn require_one(updated: usize, what: &str, id: i64) -> Result<(), DatabaseError> {
    if updated != 1 {
        return Err(damaged(format!(
            "{what} {id} is missing or has already ended"
        )));
    }
    Ok(())
}
