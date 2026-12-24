//! Native Dirac DAY ingestion and read-only
//! historical wrapper inspection.

use dirac_paper_proposal::SourceMetadata;

use dirac_paper_proposal::day::{
    DayError,
    DayHandoff,
    DayProposal as NativeDay,
    INSTRUCTION,
};

use dirac_paper_proposal::freshness::{
    FreshnessError,
    check_replay,
};

use dirac_paper_proposal::{
    PaperHandoff,
    PaperProposal,
};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{DiracError, DiracResult};

pub use dirac_paper_proposal::day::SCHEMA as DAY_SCHEMA;
pub use dirac_paper_proposal::handoff::MAX_DOCUMENT_BYTES;

pub const HISTORICAL_DAY_SCHEMA: &str =
    "dirac-planck-day-limit-v1";

pub const MAX_REPLAY_AGE_NS: u64 =
    1_000_000_000;

const LEGACY_SCHEMA: &str =
    "dirac-paper-handoff-v1";

const MAX_HISTORICAL_BYTES: usize =
    8 * 1024 * 1024;

#[derive(Deserialize)]
struct SchemaProbe {
    schema: String,
    instruction: Option<String>,
    post_only: Option<bool>,
}

// Read only after Dirac has validated the complete
// typed document.

#[derive(Deserialize)]
struct BasisProbe {
    recorded_basis: BasisIdentity,
}

#[derive(Deserialize)]
struct BasisIdentity {
    proposal_id: String,
}

#[derive(Debug, Clone)]
pub struct DayProposal {
    native: NativeDay,
    origin_id: String,
    limit_ticks: u64,
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value.bytes().all(|b| {
            b.is_ascii_digit()
                || matches!(b, b'a'..=b'f')
        })
}

fn validate_instrument(
    source: &SourceMetadata,
    lots: u64,
    ticks: i64,
) -> DiracResult<u64> {
    let i = &source.instrument;

    if i.id != "CRYPTO:SPOT:BTC:USD"
        || i.base_asset != "BTC"
        || i.quote_asset != "USD"
        || i.base_atoms_per_unit != 100_000_000
        || i.quote_atoms_per_unit != 100
        || i.base_atoms_per_lot != 1
        || i.price_tick_quote_atoms != 1
        || source.instrument_spec_version != 1
        || lots == 0
        || ticks <= 0
    {
        return Err(
            DiracError::UnsupportedInstrument,
        );
    }

    u64::try_from(ticks).map_err(|_| {
        DiracError::UnsupportedInstrument
    })
}

fn native_error(error: DayError) -> DiracError {
    match error {
        DayError::InvalidDocument => {
            DiracError::InvalidDocument
        }

        DayError::InconsistentIdentity => {
            DiracError::InvalidIdentity
        }

        DayError::WrongScope => {
            DiracError::WrongScope
        }

        DayError::Basis(error) => {
            DiracError::Handoff(error)
        }
    }
}

/// The only decoder that produces a proposal
/// eligible for new risk admission.
pub fn read_day_proposal(
    text: &str,
    expected_run: &str,
    expected_account: &str,
) -> DiracResult<DayProposal> {
    if text.is_empty()
        || text.len() > MAX_DOCUMENT_BYTES
    {
        return Err(DiracError::InvalidDocument);
    }

    let probe: SchemaProbe =
        serde_json::from_str(text)
            .map_err(|_| DiracError::InvalidDocument)?;

    if matches!(
        probe.schema.as_str(),
        LEGACY_SCHEMA | HISTORICAL_DAY_SCHEMA
    ) {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    if probe.schema != DAY_SCHEMA {
        return Err(DiracError::UnsupportedSchema);
    }

    if probe.instruction.as_deref()
        != Some(INSTRUCTION)
        || probe.post_only != Some(false)
    {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    let handoff = DayHandoff::from_json(text)
        .map_err(native_error)?;

    let native = handoff
        .reproduce_for(
            expected_run,
            expected_account,
        )
        .map_err(native_error)?;

    if native.environment() != "paper"
        || native.execution_venue() != "planck"
        || native.side() != "buy"
        || native.instruction() != INSTRUCTION
        || native.post_only()
    {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    let basis: BasisProbe =
        serde_json::from_str(text)
            .map_err(|_| DiracError::InvalidDocument)?;

    let origin_id =
        basis.recorded_basis.proposal_id;

    if !valid_digest(&origin_id)
        || !valid_digest(
            &native.context().proposal_id,
        )
        || origin_id
            == native.context().proposal_id
    {
        return Err(DiracError::InvalidIdentity);
    }

    let limit_ticks = validate_instrument(
        native.source(),
        native.quantity_lots(),
        native.limit_price_ticks(),
    )?;

    Ok(DayProposal {
        native,
        origin_id,
        limit_ticks,
    })
}

impl DayProposal {
    pub fn proposal_id(&self) -> &str {
        &self.native.context().proposal_id
    }

    pub fn origin_id(&self) -> &str {
        &self.origin_id
    }

    pub fn run_id(&self) -> &str {
        &self.native.run().run_id
    }

    pub fn account_id(&self) -> &str {
        &self.native.run().account_id
    }

    pub fn sequence(&self) -> u64 {
        self.native.input().quote.sequence()
    }

    pub fn lots(&self) -> u64 {
        self.native.quantity_lots()
    }

    pub fn limit_ticks(&self) -> u64 {
        self.limit_ticks
    }

    pub fn created_at_ns(&self) -> u64 {
        self.native.context().created_at_ns
    }

    pub fn valid_until_ns(&self) -> u64 {
        self.native.context().valid_until_ns
    }

    pub fn instrument_id(&self) -> &str {
        &self.native.source().instrument.id
    }

    pub fn spec_version(&self) -> u64 {
        self.native.source().instrument_spec_version
    }

    pub fn client_order_id(&self) -> &str {
        self.proposal_id()
    }

    pub fn approval_id(&self) -> String {
        format!(
            "risk-dirac-{}",
            self.proposal_id(),
        )
    }

    /// An independent recorded clock never
    /// confers live market freshness.
    pub fn validate_replay(
        &self,
        replay_now_ns: u64,
    ) -> DiracResult<()> {
        check_replay(
            &self.native,
            replay_now_ns,
            MAX_REPLAY_AGE_NS,
        )
        .map_err(|error| match error {
            FreshnessError::ClockBeforeInput => {
                DiracError::ReplayNotYetValid
            }

            FreshnessError::Expired => {
                DiracError::ReplayExpired
            }

            FreshnessError::StaleInput => {
                DiracError::StaleReplayInput
            }

            FreshnessError::RecordedInputNotLive => {
                DiracError::UnsupportedInstruction
            }
        })
    }
}

// Historical wrapper decoding is deliberately
// a separate, non-admissible type.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoricalDocument {
    schema: String,
    instruction: String,
    proposal_id: String,
    source_handoff_json: String,
}

#[derive(Debug, Clone)]
pub struct HistoricalDayProposal {
    proposal_id: String,
    origin: PaperProposal,
    limit_ticks: u64,
}

impl HistoricalDayProposal {
    pub fn proposal_id(&self) -> &str {
        &self.proposal_id
    }

    pub fn origin_id(&self) -> &str {
        &self.origin.context().proposal_id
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
}

/// Legacy wrapper digest only.
///
/// Never use this function to derive a native v2 ID.
pub fn day_proposal_id(
    origin_id: &str,
) -> DiracResult<String> {
    if !valid_digest(origin_id) {
        return Err(DiracError::InvalidIdentity);
    }

    let mut hash = Sha256::new();

    for field in [
        HISTORICAL_DAY_SCHEMA,
        "day-limit",
        origin_id,
    ] {
        hash.update(
            (field.len() as u64).to_be_bytes(),
        );

        hash.update(field.as_bytes());
    }

    Ok(format!("{:x}", hash.finalize()))
}

/// Inspect a historical wrapper.
///
/// No conversion to DayProposal is exposed.
pub fn read_historical_day_proposal(
    text: &str,
    expected_run: &str,
    expected_account: &str,
) -> DiracResult<HistoricalDayProposal> {
    if text.is_empty()
        || text.len() > MAX_HISTORICAL_BYTES
    {
        return Err(DiracError::InvalidDocument);
    }

    let document: HistoricalDocument =
        serde_json::from_str(text)
            .map_err(|_| DiracError::InvalidDocument)?;

    if document.schema != HISTORICAL_DAY_SCHEMA {
        return Err(DiracError::UnsupportedSchema);
    }

    if document.instruction != "day-limit" {
        return Err(
            DiracError::UnsupportedInstruction,
        );
    }

    let origin =
        PaperHandoff::from_json(
            &document.source_handoff_json,
        )?
        .reproduce_for(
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

    let proposal_id = day_proposal_id(
        &origin.context().proposal_id,
    )?;

    if document.proposal_id != proposal_id {
        return Err(DiracError::InvalidIdentity);
    }

    let limit_ticks = validate_instrument(
        origin.source(),
        origin.quantity_lots(),
        origin.limit_price_ticks(),
    )?;

    Ok(HistoricalDayProposal {
        proposal_id,
        origin,
        limit_ticks,
    })
}
