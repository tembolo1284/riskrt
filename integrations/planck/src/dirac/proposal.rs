//! Versioned, explicitly DAY-limit paper proposals.
//!
//! The original v1 Dirac artifact remains unchanged.
//! The new identity binds an explicitly selected DAY
//! instruction to that reproduced research artifact.

use dirac_paper_proposal::{
    PaperHandoff, PaperProposal,
};

use serde::Deserialize;

use sha2::{Digest, Sha256};

use super::{
    DiracError, DiracResult,
};

pub const DAY_SCHEMA: &str =
    "dirac-planck-day-limit-v1";

const LEGACY_SCHEMA: &str =
    "dirac-paper-handoff-v1";

const DAY_INSTRUCTION: &str =
    "day-limit";

const MAX_ENVELOPE_BYTES: usize =
    8 * 1024 * 1024;

#[derive(Deserialize)]
struct SchemaProbe {
    schema: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DayDocument {
    schema: String,

    instruction: String,

    proposal_id: String,

    source_handoff_json: String,
}

#[derive(Debug, Clone)]
pub struct DayProposal {
    proposal_id: String,

    origin: PaperProposal,

    limit_ticks: u64,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|byte| {
            byte.is_ascii_digit()
                || matches!(byte, b'a'..=b'f')
        })
}

fn put_text(hash: &mut Sha256, text: &str) {
    hash.update(
        (text.len() as u64).to_be_bytes(),
    );

    hash.update(text.as_bytes());
}

/// Distinct identity for the explicitly selected
/// Planck DAY-limit proposal.
pub fn day_proposal_id(
    origin_id: &str,
) -> DiracResult<String> {
    if !valid_digest(origin_id) {
        return Err(
            DiracError::InvalidIdentity,
        );
    }

    let mut hash = Sha256::new();

    put_text(&mut hash, DAY_SCHEMA);

    put_text(&mut hash, DAY_INSTRUCTION);

    put_text(&mut hash, origin_id);

    Ok(format!(
        "{:x}",
        hash.finalize(),
    ))
}

/// Reproduce and validate a versioned DAY artifact.
///
/// The expected run and account are provided by the
/// consumer rather than trusted from the document.
pub fn read_day_proposal(
    text: &str,
    expected_run: &str,
    expected_account: &str,
) -> DiracResult<DayProposal> {
    if text.is_empty()
        || text.len() > MAX_ENVELOPE_BYTES
    {
        return Err(
            DiracError::InvalidDocument,
        );
    }

    let probe: SchemaProbe =
        serde_json::from_str(text)
            .map_err(|_| {
                DiracError::InvalidDocument
            })?;

    if probe.schema == LEGACY_SCHEMA {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    if probe.schema != DAY_SCHEMA {
        return Err(
            DiracError::UnsupportedSchema,
        );
    }

    let document: DayDocument =
        serde_json::from_str(text)
            .map_err(|_| {
                DiracError::InvalidDocument
            })?;

    if document.schema != DAY_SCHEMA
        || document.instruction != DAY_INSTRUCTION
    {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    let handoff = PaperHandoff::from_json(
        &document.source_handoff_json,
    )?;

    let origin = handoff.reproduce_for(
        expected_run,
        expected_account,
    )?;

    if origin.environment() != "paper"
        || origin.execution_venue() != "planck"
        || origin.side() != "buy"
        || origin.instruction() != "post-only-gtc"
    {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    let source = origin.source();

    let instrument = &source.instrument;

    if instrument.id != "CRYPTO:SPOT:BTC:USD"
        || instrument.base_asset != "BTC"
        || instrument.quote_asset != "USD"
        || instrument.base_atoms_per_unit
            != 100_000_000
        || instrument.quote_atoms_per_unit != 100
        || instrument.base_atoms_per_lot != 1
        || instrument.price_tick_quote_atoms != 1
        || source.instrument_spec_version != 1
    {
        return Err(
            DiracError::UnsupportedInstrument,
        );
    }

    let expected_id = day_proposal_id(
        &origin.context().proposal_id,
    )?;

    if document.proposal_id != expected_id {
        return Err(
            DiracError::InvalidIdentity,
        );
    }

    let limit_ticks =
        u64::try_from(origin.limit_price_ticks())
            .map_err(|_| {
                DiracError::UnsupportedInstrument
            })?;

    if limit_ticks == 0
        || origin.quantity_lots() == 0
    {
        return Err(
            DiracError::UnsupportedInstrument,
        );
    }

    Ok(DayProposal {
        proposal_id: expected_id,

        origin,

        limit_ticks,
    })
}

impl DayProposal {
    pub fn proposal_id(&self) -> &str {
        &self.proposal_id
    }

    pub fn origin_id(&self) -> &str {
        &self.origin.context().proposal_id
    }

    pub fn run_id(&self) -> &str {
        &self.origin.run().run_id
    }

    pub fn account_id(&self) -> &str {
        &self.origin.run().account_id
    }

    pub fn sequence(&self) -> u64 {
        self.origin.input().quote.sequence()
    }

    pub fn lots(&self) -> u64 {
        self.origin.quantity_lots()
    }

    pub fn limit_ticks(&self) -> u64 {
        self.limit_ticks
    }

    pub fn created_at_ns(&self) -> u64 {
        self.origin.context().created_at_ns
    }

    pub fn valid_until_ns(&self) -> u64 {
        self.origin.context().valid_until_ns
    }

    pub fn instrument_id(&self) -> &str {
        &self.origin.source().instrument.id
    }

    pub fn spec_version(&self) -> u64 {
        self.origin.source()
            .instrument_spec_version
    }

    /// The complete DAY proposal digest fits Pauli's
    /// existing 64-character ClientOrderId limit.
    pub fn client_order_id(&self) -> &str {
        self.proposal_id()
    }

    pub fn approval_id(&self) -> String {
        format!(
            "risk-dirac-{}",
            self.proposal_id(),
        )
    }
}
