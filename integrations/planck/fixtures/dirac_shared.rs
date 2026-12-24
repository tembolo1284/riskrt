//! Reproducible shared Dirac integration fixtures.
//!
//! Native DAY semantics are constructed by Dirac.

#![allow(dead_code)]

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;

use dirac_paper_proposal::{
    Decision,
    PaperHandoff,
    RecordedDataset,
    RunScope,
    SourceMetadata,
    StrategyConfig,
    dataset_sha256,
    propose_at,
};

use dirac_paper_proposal::day::{
    DayDecision,
    DayHandoff,
};

use dirac_rv::instrument::{
    InstrumentKind,
    InstrumentSpec,
};

use riskrt_planck::dirac::{
    HISTORICAL_DAY_SCHEMA,
    day_proposal_id,
};

use serde_json::json;

pub const RUN_ID: &str =
    "paper-run-001";

pub const ACCOUNT_ID: &str =
    "paper-account-001";

pub const RAW_QUOTES: &str =
    include_str!(
        "../../../../dirac/fixtures/paper-quotes.csv"
    );

type FixtureResult<T> =
    Result<T, Box<dyn std::error::Error>>;

fn inputs(
    sequence: u64,
) -> FixtureResult<(
    RecordedDataset,
    usize,
    RunScope,
)> {
    let source = SourceMetadata {
        dataset_id:
            "paper-quotes-v1".to_owned(),

        dataset_sha256:
            dataset_sha256(RAW_QUOTES),

        source_venue:
            "synthetic-planck-fixture".to_owned(),

        stream_id:
            "btc-usd-book".to_owned(),

        generation:
            "fixture-generation-1".to_owned(),

        instrument_spec_version: 1,

        instrument: InstrumentSpec {
            id:
                "CRYPTO:SPOT:BTC:USD".to_owned(),

            base_asset: "BTC".to_owned(),
            quote_asset: "USD".to_owned(),

            base_atoms_per_unit: 100_000_000,
            quote_atoms_per_unit: 100,

            base_atoms_per_lot: 1,
            price_tick_quote_atoms: 1,

            kind: InstrumentKind::Spot,
        },
    };

    let dataset =
        RecordedDataset::load(
            source,
            RAW_QUOTES,
        )?;

    let index = dataset
        .records()
        .iter()
        .position(|record| {
            record.quote.sequence() == sequence
        })
        .ok_or_else(|| {
            std::io::Error::other(
                "unknown fixture sequence",
            )
        })?;

    let run = RunScope {
        run_id: RUN_ID.to_owned(),
        account_id: ACCOUNT_ID.to_owned(),
    };

    Ok((dataset, index, run))
}

pub fn legacy_json(
    sequence: u64,
) -> FixtureResult<String> {
    let (dataset, index, run) =
        inputs(sequence)?;

    let Decision::Proposed(proposal) =
        propose_at(
            &dataset,
            index,
            &run,
            StrategyConfig::default(),
        )?
    else {
        return Err(
            std::io::Error::other(
                "fixture sequence was skipped",
            )
            .into(),
        );
    };

    let handoff =
        PaperHandoff::from_proposal(
            &proposal,
            RAW_QUOTES,
        )?;

    Ok(handoff.to_json()?)
}

pub fn day_json(
    sequence: u64,
) -> FixtureResult<String> {
    let (dataset, index, run) =
        inputs(sequence)?;

    let DayDecision::Proposed(handoff) =
        DayHandoff::propose(
            &dataset,
            index,
            &run,
            StrategyConfig::default(),
            RAW_QUOTES,
        )?
    else {
        return Err(
            std::io::Error::other(
                "fixture sequence was skipped",
            )
            .into(),
        );
    };

    Ok(handoff.to_json()?)
}

pub fn historical_json(
    sequence: u64,
) -> FixtureResult<String> {
    let legacy = legacy_json(sequence)?;

    let original =
        PaperHandoff::from_json(&legacy)?
            .reproduce_for(
                RUN_ID,
                ACCOUNT_ID,
            )?;

    let proposal_id = day_proposal_id(
        &original.context().proposal_id,
    )?;

    let envelope = json!({
        "schema": HISTORICAL_DAY_SCHEMA,
        "instruction": "day-limit",
        "proposal_id": proposal_id,
        "source_handoff_json": legacy,
    });

    Ok(
        serde_json::to_string_pretty(&envelope)?
            + "\n",
    )
}

fn write_new(
    path: &Path,
    text: &str,
) -> FixtureResult<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)?;

    file.write_all(text.as_bytes())?;
    file.sync_all()?;

    Ok(())
}

pub fn write_artifacts(
    root: &Path,
) -> FixtureResult<()> {
    write_new(
        &root.join("legacy-sequence-2.json"),
        &legacy_json(2)?,
    )?;

    write_new(
        &root.join("day-sequence-2.json"),
        &day_json(2)?,
    )?;

    write_new(
        &root.join("day-sequence-7.json"),
        &day_json(7)?,
    )?;

    File::open(root)?.sync_all()?;

    Ok(())
}
