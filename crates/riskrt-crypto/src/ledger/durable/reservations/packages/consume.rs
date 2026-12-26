use super::{
    Acceptance, Approval, Config, Consumption, Error, Instruction, Issuer, LegRecord, Progress,
    Result, Risk, Role, State,
    activity::{self, Step},
};
use crate::approval::valid_identifier;
use std::path::Path;

impl Config {
    /// Shared-lock inspection. Use the full progress sequence as the recovery floor.
    pub fn inspect_progress(
        &self,
        path: impl AsRef<Path>,
        minimum: u64,
        now: u64,
    ) -> Result<Progress> {
        self.load(path.as_ref(), minimum, false, false)?
            .progress(now)
    }
}

impl Issuer {
    pub fn progress(&self, now: u64) -> Result<Progress> {
        Ok(self.current(now)?.progress.clone())
    }

    /// Spend a single paper leg once. Duplicate consumption is always refused.
    pub fn consume(
        &mut self,
        a: &Approval,
        order: &Instruction,
        attempt: &str,
        now: u64,
    ) -> Result<Consumption> {
        let s = self.current(now)?;
        if s.active()? != a || &a.instruction(order.role) != order {
            return Err(Risk::Conflict.into());
        }
        if !valid_identifier(attempt) {
            return Err(Risk::Identity.into());
        }
        let step = Step {
            at: now,
            role: order.role,
            attempt: attempt.into(),
            proof: None,
        };
        self.commit_leg(step, |row| Some(row.consumption.clone()))
    }

    /// Caller must independently establish paper acceptance for this exact use.
    /// Admission evidence records no fill and never returns new send authority.
    pub fn record_paper_acceptance(
        &mut self,
        used: &Consumption,
        reference: &str,
        now: u64,
    ) -> Result<Acceptance> {
        let s = self.current(now)?;
        s.active()?;
        let role = used.instruction.role;
        let row = s.progress.record(role).ok_or(Risk::Conflict)?;
        if &row.consumption != used {
            return Err(Risk::Conflict.into());
        }
        if let Some(old) = &row.acceptance {
            if old.reference == reference {
                return Ok(old.clone());
            }
            return Err(Risk::Conflict.into());
        }
        if !valid_identifier(reference) {
            return Err(Risk::Identity.into());
        }
        let step = Step {
            at: now,
            role,
            attempt: used.attempt_id.clone(),
            proof: Some(reference.into()),
        };
        self.commit_leg(step, |row| row.acceptance.clone())
    }

    fn commit_leg<T>(
        &mut self,
        step: Step,
        extract: impl FnOnce(&LegRecord) -> Option<T>,
    ) -> Result<T> {
        let s = self.current(step.at)?;
        let next = s.candidate(&step)?;
        let value = next
            .record(step.role)
            .and_then(extract)
            .ok_or(Error::Diverged)?;
        let (c, r) = activity::encode(s.active()?, &step, &next);
        let mut state = self.state.take().ok_or(Error::Poisoned)?;
        self.files.append_encoded(&c, &r)?;
        state.progress = next;
        self.state = Some(state);
        Ok(value)
    }
}

impl State {
    /// Paper requests and disk replay follow the same transition.
    fn candidate(&self, step: &Step) -> Result<Progress> {
        let a = self.active()?;
        let p = &self.progress;
        if step.at < p.at {
            return Err(Risk::Time.into());
        }
        if !valid_identifier(&step.attempt) {
            return Err(Risk::Identity.into());
        }
        let mut next = p.clone();
        let sequence = p.sequence.checked_add(1).ok_or(Risk::Overflow)?;
        let at = step.at;
        let slot = match step.role {
            Role::Spot => &mut next.spot,
            Role::Linear => &mut next.linear,
        };
        if let Some(reference) = &step.proof {
            let row = slot.as_mut().ok_or(Risk::Conflict)?;
            if row.consumption.attempt_id != step.attempt || row.acceptance.is_some() {
                return Err(Risk::Conflict.into());
            }
            if !valid_identifier(reference) {
                return Err(Risk::Identity.into());
            }
            if self.prior_release(reference)
                || p.records().any(|r| {
                    r.acceptance
                        .as_ref()
                        .is_some_and(|v| &v.reference == reference)
                })
            {
                return Err(Risk::Duplicate.into());
            }
            row.acceptance = Some(Acceptance {
                consumption_id: (a.id().0, row.consumption.sequence),
                reference: reference.clone(),
                sequence,
                at,
            });
        } else {
            if slot.is_some()
                || p.records()
                    .any(|r| r.consumption.attempt_id == step.attempt)
            {
                return Err(Risk::Duplicate.into());
            }
            if at >= a.expires_at() {
                return Err(Risk::Time.into());
            }
            if self.fills.started() || p.pending().is_some() {
                return Err(Risk::Active.into());
            }
            let consumption = Consumption {
                approval: a.clone(),
                instruction: a.instruction(step.role),
                attempt_id: step.attempt.clone(),
                sequence,
                at,
            };
            *slot = Some(LegRecord {
                consumption,
                acceptance: None,
            });
        }
        next.sequence = sequence;
        next.at = at;
        Ok(next)
    }

    pub(super) fn replay_leg(&mut self, c: &[u8], r: &[u8]) -> Result<()> {
        let step = activity::decode(c)?;
        let next = self.candidate(&step)?;
        let (expected, result) = activity::encode(self.active()?, &step, &next);
        if expected != c || result != r {
            return Err(Error::Diverged);
        }
        self.progress = next;
        Ok(())
    }
}
