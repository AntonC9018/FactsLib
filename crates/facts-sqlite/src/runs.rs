//! The tables of runs, attempts and what they read. A job has no table: it is a rule and the id of
//! its anchor fact, or of its partition.

use facts_core::{
    AnchorId, AttemptEnding, AttemptFailure, AttemptId, DatabaseError, FactId, FailureKind,
    Fingerprint, ImplementationVersion, Input, InputId, InputRole, JobId, KindId, MadeBy,
    NewAttempts, NewRerunRequest, Observation, Observed, PartitionId, RerunRequest, Rule, RuleId,
    RunEnding, RunId, Schema, StoredAttempt, StoredJob, StoredMatch, StoredRun, Timestamp,
    VersionId,
};
use rusqlite::{Connection, params};

use crate::columns::{Columns, execute, query, read_rows};
use crate::counting::{Joined, JoinedFacts, check_maker, is_current, is_lost};
use crate::error::{damaged, internal, map_sqlite_error};
use crate::schema_sql::{compared_columns, kind_versions_table, read_id};
use crate::with::{Reads, With};

const RUN_FINISHED: i64 = 1;
const RUN_CANCELLED: i64 = 2;
const RUN_INTERRUPTED: i64 = 3;

const ATTEMPT_ACCEPTED: i64 = 1;
const ATTEMPT_FAILED: i64 = 2;
const ATTEMPT_CANCELLED: i64 = 3;
const ATTEMPT_REJECTED: i64 = 4;
const ATTEMPT_INTERRUPTED: i64 = 5;

const SEARCH_FOUND_NOTHING: i64 = 0;
/// The observations have the facts: one for a lookup, any number for a set.
const SEARCH_FOUND: i64 = 1;
/// The facts are not saved, because the job needs one.
const SEARCH_FOUND_SEVERAL: i64 = 2;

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

/// Returns the runs of all partitions that have not ended.
pub(crate) fn open_runs(conn: &Connection) -> Result<Vec<(PartitionId, RunId)>, DatabaseError> {
    query(
        conn,
        "SELECT partition_id, run_id FROM facts_runs WHERE ending IS NULL",
        [],
        |mut columns| {
            Ok((
                PartitionId(columns.integer("partition_id")?),
                RunId(columns.integer("run_id")?),
            ))
        },
    )
}

pub(crate) fn read_jobs(
    conn: &Connection,
    partition: PartitionId,
    schema: &Schema,
    rule_id: RuleId,
    rule: &Rule,
    anchors: Option<&[AnchorId]>,
) -> Result<Vec<StoredJob>, DatabaseError> {
    let reads = if anchors.is_some() {
        Reads::Some
    } else {
        Reads::Partition
    };
    let sql = select_jobs(schema, rule, reads)?;
    let anchor_input = rule.anchor().map(|(input, _)| input);
    let read_job = |columns: Columns<'_>| {
        let job = read_job(columns, anchor_input)?;
        if let Some((_, input)) = rule.anchor()
            && let Some(made_by) = job.anchor_fact.and_then(|fact| fact.made_by)
        {
            check_maker(schema, input.kind, job.anchor.0, made_by.rule)?;
        }
        Ok(job)
    };
    let statement = |condition: &str| {
        conn.prepare(&format!("{sql}{condition}"))
            .map_err(map_sqlite_error)
    };
    let mut jobs = match anchors {
        None => read_rows(
            &mut statement(" ORDER BY j.anchor_id ASC")?,
            params![partition.0, rule_id.0],
            read_job,
        )?,
        Some(anchors) => {
            let mut statement = statement(" AND j.anchor_id = ?3")?;
            let mut jobs = Vec::with_capacity(anchors.len());
            for anchor in anchors {
                jobs.extend(read_rows(
                    &mut statement,
                    params![partition.0, rule_id.0, anchor.0],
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
    let mut checked = Vec::new();
    for (input, declared) in rule.inputs_with_ids() {
        if declared.role != InputRole::Anchor {
            // Before single jobs are read, all were read once.
            if anchors.is_none() && !checked.contains(&declared.kind) {
                check_searched_facts(conn, partition, schema, declared.kind)?;
                checked.push(declared.kind);
            }
            read_searches(conn, input, declared, &mut jobs)?;
        }
    }
    Ok(jobs)
}

/// Checks the facts of `kind` that a search would miss because of damage. Otherwise jobs would run
/// without them.
fn check_searched_facts(
    conn: &Connection,
    partition: PartitionId,
    schema: &Schema,
    kind: KindId,
) -> Result<(), DatabaseError> {
    let declared = schema
        .kind(kind)
        .ok_or_else(|| internal(format!("unknown kind id: {}", kind.0)))?;
    let differences = compared_columns(declared.key_properties())?
        .iter()
        .map(|(column, _, _)| format!(" OR v.{column} IS NOT f.{column}"))
        .collect::<Vec<_>>()
        .concat();
    let source = JoinedFacts::new(schema, kind, Joined::Counted, Reads::Partition)?;
    let found = query(
        conn,
        &format!(
            "{}SELECT f.fact_id
{}
WHERE f.partition_id = ?1
    AND (({}) OR (v.version_id IS NOT NULL AND v.retracted IS NOT 1
        AND (v.retracted IS NOT 0 OR v.partition_id IS NOT f.partition_id{differences})))
LIMIT 1",
            source.with,
            source.facts_first(),
            is_lost(schema, kind)
        ),
        params![partition.0],
        |mut columns| columns.integer("fact_id"),
    )?;
    match found.first() {
        None => Ok(()),
        Some(fact) => Err(damaged(format!(
            "the current version of fact {fact} is missing, or has an invalid retracted flag, partition or key"
        ))),
    }
}

/// Adds what the latest attempts of `jobs` found in the lookup or set `input`.
fn read_searches(
    conn: &Connection,
    input: InputId,
    declared: &Input,
    jobs: &mut [StoredJob],
) -> Result<(), DatabaseError> {
    let mut statement = conn
        .prepare(&format!(
            "SELECT s.outcome, v.fact_id, o.version_id, o.projection
             FROM (SELECT ?1 AS attempt_id, ?2 AS input_position) i
             LEFT JOIN facts_searches s
                 ON s.attempt_id = i.attempt_id AND s.input_position = i.input_position
             LEFT JOIN facts_observations o
                 ON o.attempt_id = i.attempt_id AND o.input_position = i.input_position
             LEFT JOIN {} v ON v.version_id = o.version_id",
            kind_versions_table(declared.kind)
        ))
        .map_err(map_sqlite_error)?;
    let is_set = matches!(declared.role, InputRole::LookupSet(_));
    for attempt in jobs
        .iter_mut()
        .filter_map(|job| job.latest_attempt.as_mut())
    {
        let id = attempt.attempt.0;
        let found = read_rows(&mut statement, params![id, input.0], |mut columns| {
            let outcome = columns.optional_integer("outcome")?;
            let fact = columns.optional_integer("fact_id")?;
            let version = columns.optional_integer("version_id")?;
            let projection = columns.optional_hash("projection")?;
            match (outcome, fact, version, projection) {
                // The attempt did not search, because of what an earlier lookup found.
                (None, None, None, None) => Ok(None),
                (Some(SEARCH_FOUND_NOTHING), None, None, None) => Ok(Some(Observed::Nothing)),
                (Some(SEARCH_FOUND_SEVERAL), None, None, None) => Ok(Some(Observed::Several)),
                (Some(SEARCH_FOUND), Some(fact), Some(version), Some(projection)) => {
                    Ok(Some(Observed::Found {
                        fact: FactId(fact),
                        version: VersionId(version),
                        projection,
                    }))
                }
                _ => Err(damaged(format!(
                    "what attempt {id} found for input {} does not fit its outcome {outcome:?}",
                    input.0
                ))),
            }
        })?;
        if found.len() > 1 && !is_set {
            return Err(damaged(format!(
                "attempt {id} found several facts for input {}",
                input.0
            )));
        }
        let outcomes = found.into_iter().flatten();
        attempt
            .observed
            .extend(outcomes.map(|outcome| Observation { input, outcome }));
    }
    Ok(())
}

/// Selects the jobs in partition `?1` of rule `?2`, with what the latest attempt read as the anchor.
/// Without an anchor, that is an observation which no search made, and so damage.
fn select_jobs(schema: &Schema, rule: &Rule, reads: Reads) -> Result<String, DatabaseError> {
    let (mut with, anchors) = if let Some((_, input)) = rule.anchor() {
        let source = JoinedFacts::new(schema, input.kind, Joined::Counted, reads)?;
        // An anchor fact without a valid version stays, so that reading it reports damage.
        let anchors = format!(
            "SELECT f.fact_id AS anchor_id, v.retracted IS NOT 0 AS is_damaged, v.version_id,
    v.attempt_id, v.made_by_rule, v.made_by_anchor_id
{}
WHERE f.partition_id = ?1 AND {}",
            source.facts_first(),
            is_current(schema, input.kind)
        );
        (source.with, anchors)
    } else {
        let anchors = "SELECT ?1 AS anchor_id, 0 AS is_damaged, NULL AS version_id,
    NULL AS attempt_id, NULL AS made_by_rule, NULL AS made_by_anchor_id";
        (With::default(), anchors.to_owned())
    };
    with.add("anchors", &anchors);
    let is_of_anchor = match rule.anchor() {
        Some((input, _)) => format!("o.input_position = {}", input.0),
        None => "NOT EXISTS (
             SELECT 1 FROM facts_searches s
             WHERE s.attempt_id = o.attempt_id AND s.input_position = o.input_position
         )"
        .to_owned(),
    };
    // Only the latest request matters: an attempt that answers it answers the earlier ones too.
    Ok(format!(
        "{with}SELECT j.anchor_id, j.is_damaged, j.version_id,
    j.attempt_id, j.made_by_rule, j.made_by_anchor_id,
    m.run_id, a.attempt_id, a.run_id, a.implementation_version, a.ending,
    o.version_id, o.projection, r.request_id IS NOT NULL, r.latest_attempt_id
FROM anchors j
LEFT JOIN facts_attempts m ON m.attempt_id = j.attempt_id
LEFT JOIN facts_attempts a ON a.attempt_id = (
    SELECT MAX(latest.attempt_id) FROM facts_attempts latest
    WHERE latest.rule_position = ?2 AND latest.anchor_id = j.anchor_id
)
LEFT JOIN facts_observations o ON o.attempt_id = a.attempt_id AND {is_of_anchor}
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

fn read_job(
    mut columns: Columns<'_>,
    anchor_input: Option<InputId>,
) -> Result<StoredJob, DatabaseError> {
    let anchor = AnchorId(columns.integer("anchor_id")?);
    if columns.integer("is_damaged")? != 0 {
        return Err(damaged(format!(
            "the current version of fact {} is missing or has an invalid retracted flag",
            anchor.0
        )));
    }
    let version = columns.optional_integer("version_id")?;
    let (made_by, made_in) = read_maker(&mut columns, anchor.0)?;
    let anchor_fact = version.map(|version| StoredMatch {
        fact: FactId(anchor.0),
        version: VersionId(version),
        made_by,
        made_in,
    });
    let attempt = columns.optional_integer("attempt_id")?;
    let run = columns.optional_integer("run_id")?;
    let implementation_version = columns.optional_integer("implementation_version")?;
    let ending = columns.optional_integer("ending")?;
    let outcome = match (
        columns.optional_integer("version_id")?,
        columns.optional_hash("projection")?,
    ) {
        (Some(version), Some(projection)) => Some(Observed::Found {
            fact: FactId(anchor.0),
            version: VersionId(version),
            projection,
        }),
        (None, None) => None,
        (Some(_), None) | (None, Some(_)) => {
            return Err(damaged("an observation has no version or projection"));
        }
    };
    if attempt.is_some() && outcome.is_some() != anchor_fact.is_some() {
        return Err(damaged(format!(
            "the latest attempt on anchor {} has a missing or unexpected observation",
            anchor.0
        )));
    }
    let observed = anchor_input
        .zip(outcome)
        .map(|(input, outcome)| Observation { input, outcome })
        .into_iter()
        .collect();
    let latest_attempt = match (attempt, run, implementation_version) {
        (Some(attempt), Some(run), Some(version)) => Some(StoredAttempt {
            attempt: AttemptId(attempt),
            run: RunId(run),
            implementation_version: read_implementation_version(version)?,
            observed,
            accepted: is_accepted(ending)?,
        }),
        (None, None, None) => None,
        _ => {
            return Err(damaged("an attempt has no run or implementation version"));
        }
    };
    let has_request = columns.integer("request_id IS NOT NULL")? != 0;
    let after = columns.optional_integer("latest_attempt_id")?;
    Ok(StoredJob {
        anchor,
        anchor_fact,
        latest_attempt,
        rerun_request: has_request.then(|| RerunRequest {
            after: after.map(AttemptId),
        }),
    })
}

/// Reads the job that output the current version of `fact` and the run in which it did, from the
/// columns `attempt_id`, `made_by_rule`, `made_by_anchor_id` and `run_id`.
pub(crate) fn read_maker(
    columns: &mut Columns<'_>,
    fact: i64,
) -> Result<(Option<JobId>, Option<RunId>), DatabaseError> {
    let made_by = read_made_by(columns)?.map(|made_by| made_by.job);
    let made_in = columns.optional_integer("run_id")?.map(RunId);
    if made_by.is_some() != made_in.is_some() {
        return Err(damaged(format!(
            "the attempt that output fact {fact} is missing"
        )));
    }
    Ok((made_by, made_in))
}

fn read_implementation_version(version: i64) -> Result<ImplementationVersion, DatabaseError> {
    u32::try_from(version)
        .map(ImplementationVersion)
        .map_err(|err| {
            damaged(format!(
                "an attempt has invalid implementation_version {version}: {err}"
            ))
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

pub(crate) fn insert_attempts(
    conn: &Connection,
    attempts: &NewAttempts<'_>,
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
    let mut insert_search = conn
        .prepare(
            "INSERT INTO facts_searches (attempt_id, input_position, outcome) VALUES (?1, ?2, ?3)",
        )
        .map_err(map_sqlite_error)?;
    let mut insert_value = conn
        .prepare(
            "INSERT INTO facts_search_values (attempt_id, input_position, position, value)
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
                attempts.implementation_version.0,
                attempts.started_at.0
            ])
            .map_err(map_sqlite_error)?;
        for observation in &attempt.observed {
            if let Observed::Found {
                version,
                projection,
                ..
            } = observation.outcome
            {
                insert_observation
                    .execute(params![
                        attempt.attempt.0,
                        observation.input.0,
                        version.0,
                        projection.0
                    ])
                    .map_err(map_sqlite_error)?;
            }
        }
        for search in &attempt.searches {
            let outcome = attempt
                .observed
                .iter()
                .find(|observation| observation.input == search.input)
                .map(|observation| match observation.outcome {
                    Observed::Nothing => SEARCH_FOUND_NOTHING,
                    Observed::Found { .. } => SEARCH_FOUND,
                    Observed::Several => SEARCH_FOUND_SEVERAL,
                })
                .ok_or_else(|| internal("a search has no outcome"))?;
            insert_search
                .execute(params![attempt.attempt.0, search.input.0, outcome])
                .map_err(map_sqlite_error)?;
            for (position, value) in (0_i64..).zip(&search.values) {
                insert_value
                    .execute(params![
                        attempt.attempt.0,
                        search.input.0,
                        position,
                        value.as_ref().map(Fingerprint::as_bytes)
                    ])
                    .map_err(map_sqlite_error)?;
            }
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

/// Returns the attempts of the last run of `partition` that were cancelled or interrupted.
pub(crate) fn stopped_attempts(
    conn: &Connection,
    partition: PartitionId,
) -> Result<Vec<AttemptId>, DatabaseError> {
    query(
        conn,
        "SELECT attempt_id FROM facts_attempts
         WHERE run_id = (SELECT MAX(run_id) FROM facts_runs WHERE partition_id = ?1)
             AND ending IN (?2, ?3)",
        params![partition.0, ATTEMPT_CANCELLED, ATTEMPT_INTERRUPTED],
        |mut columns| Ok(AttemptId(columns.integer("attempt_id")?)),
    )
}

pub(crate) fn jobs_of_attempts(
    conn: &Connection,
    attempts: &[AttemptId],
) -> Result<Vec<JobId>, DatabaseError> {
    let mut statement = conn
        .prepare("SELECT rule_position, anchor_id FROM facts_attempts WHERE attempt_id = ?1")
        .map_err(map_sqlite_error)?;
    attempts
        .iter()
        .map(|attempt| {
            read_rows(&mut statement, params![attempt.0], |mut columns| {
                Ok(JobId {
                    rule: RuleId(read_id(&mut columns, "rule_position")?),
                    anchor: AnchorId(columns.integer("anchor_id")?),
                })
            })?
            .pop()
            .ok_or_else(|| damaged(format!("attempt {} is missing", attempt.0)))
        })
        .collect()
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
        FailureKind::SeveralFound => 3,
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
