//! Whether a Vault holds a close match for a semantic search (#846).
//!
//! Semantic search returns the nearest passages however far away they are, so
//! a full list looks the same for a real match and for gibberish. The answer
//! here is relative to the Vault and the model: sixteen meaningless strings
//! are scored against the Vault, and a search whose best passage does no
//! better than they do has no close match.
//!
//! This only describes a finished answer. It never filters, reorders or
//! rescores a result (ADR-05, ADR-15), and every failure in it means "not
//! judged" rather than a failed search.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::Connection;

use crate::cache::SqliteCache;
use crate::embed::Embedder;
use crate::vault_registry::VaultId;

use super::LayerSelection;
use super::vault_scoped::{query_vector, semantic_score};

/// Strings that mean nothing in any language: short and long, pronounceable
/// and not. The two numbers below were chosen with exactly these strings and
/// judged on other queries (the tables are on #846), so changing one string
/// means measuring again.
const PROBES: [&str; 16] = [
    "frobble wixat",
    "mox",
    "grelbin tasquor vemp",
    "dfgkl erwqz",
    "tttt ssss",
    "ploventic araskule omidrane",
    "nurb flaxo quibbent dorsley wamp ettisol",
    "zkwj pqrm vthx bdnl",
    "sklimper voondag treuzelif",
    "queltrambe ossinade",
    "4gk9 x2wq 71mb",
    "yipnar the druvish contelope of slembering frandles",
    "hollumic",
    "aeiaou ueo",
    "brask winnifle jontery",
    "wqeoiu xzmcn alskd pqowi",
];

/// How many standard deviations above the probes' average a best score, and
/// its lead over the Vault's average passage, may sit and still be no close
/// match. The lead does most of the work: some queries sit nearer to every
/// passage than others do, and the lead leaves that out.
const SCORE_DEVIATIONS: f64 = 2.5;
const LEAD_DEVIATIONS: f64 = 1.5;

/// How far past a limit counts as past it. In a Vault whose passages are all
/// alike, one passage included, every lead is zero and so is its limit, and
/// without this the rounding of 32-bit scores would decide.
const ROUNDING: f64 = 1e-4;

/// The probes' vectors under one model.
pub(crate) struct Probes {
    model: String,
    vectors: Vec<Vec<f32>>,
}

/// What a Vault's published passages were when its baseline was worked out.
/// Publication never rewrites a vector in place: a changed note's passages
/// are deleted and inserted under new, ever-rising ids. So an insertion moves
/// `newest` and a deletion alone moves `passages`. Ids start over only when
/// the cache is wiped, which calls [`CloseMatchMemory::forget_vaults`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PassageStamp {
    pub(crate) passages: i64,
    pub(crate) newest: i64,
}

/// How near meaningless text gets to one Vault's default surface.
pub(crate) struct Baseline {
    model: String,
    stamp: PassageStamp,
    /// The average of the Vault's passage vectors. A query's dot product with
    /// it is the query's average score over the Vault. `None` when the Vault
    /// has no passage to be near.
    average_passage: Option<Vec<f32>>,
    score_limit: f64,
    lead_limit: f64,
}

/// Baselines worked out so far, kept in memory beside the cache they
/// describe. Disposable: a restart works them out again.
#[derive(Default)]
pub(crate) struct CloseMatchMemory {
    probes: Mutex<Option<Arc<Probes>>>,
    baselines: Mutex<BTreeMap<VaultId, Arc<Baseline>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl CloseMatchMemory {
    /// Embed the probes with this model and keep them, if the rule was
    /// measured with it. Sixteen inferences, about a second on a desktop
    /// CPU, so the model's start runs this in the background: a search never
    /// waits for it, and is not judged until it is done.
    pub(crate) fn learn(&self, embedder: &dyn Embedder) -> Result<(), String> {
        if !embedder.close_match_measured() {
            return Ok(());
        }
        // One at a time, as a search is embedded: a quantised model gives a
        // text a slightly different vector inside a batch. The pause lets a
        // search waiting for the model go first, since its lock is not fair.
        let vectors = PROBES
            .iter()
            .map(|probe| {
                std::thread::sleep(Duration::from_millis(2));
                query_vector(embedder, probe)
            })
            .collect::<Result<Vec<_>, _>>()?;
        *lock(&self.probes) = Some(Arc::new(Probes {
            model: embedder.identity(),
            vectors,
        }));
        Ok(())
    }

    /// The probes as this model embedded them, or `None` when it has not.
    pub(super) fn probes(&self, embedder: &dyn Embedder) -> Option<Arc<Probes>> {
        let kept = lock(&self.probes).clone()?;
        (embedder.close_match_measured() && kept.model == embedder.identity()).then_some(kept)
    }

    /// Drop every Vault's baseline, for a cache whose tables were just made
    /// again: its passage ids start over, so an old stamp could match.
    pub(crate) fn forget_vaults(&self) {
        lock(&self.baselines).clear();
    }

    fn baseline(
        &self,
        cache: &SqliteCache,
        conn: &Connection,
        vault_id: VaultId,
        probes: &Probes,
    ) -> Result<Arc<Baseline>, String> {
        let stamp = cache.vault_passage_stamp(conn, vault_id)?;
        if let Some(kept) = lock(&self.baselines)
            .get(&vault_id)
            .filter(|kept| kept.stamp == stamp && kept.model == probes.model)
        {
            return Ok(kept.clone());
        }
        let baseline = Arc::new(Baseline::measure(cache, conn, vault_id, stamp, probes)?);
        lock(&self.baselines).insert(vault_id, baseline.clone());
        Ok(baseline)
    }

    /// Whether one Vault holds a close match for this query. `best_score` is
    /// the Vault's best result in the answer, or `None` when better results
    /// from other Vaults left it out, in which case it is looked up.
    pub(super) fn is_close(
        &self,
        cache: &SqliteCache,
        conn: &Connection,
        vault_id: VaultId,
        probes: &Probes,
        query_vector: &[f32],
        best_score: Option<f32>,
    ) -> Result<bool, String> {
        let baseline = self.baseline(cache, conn, vault_id, probes)?;
        let Some(average_passage) = &baseline.average_passage else {
            return Ok(false);
        };
        let best_score = match best_score {
            Some(score) => Some(score),
            None => cache
                .vault_semantic_search_layered_with_vector(
                    conn,
                    &[vault_id],
                    query_vector,
                    1,
                    &LayerSelection::default_surface(),
                )?
                .first()
                .map(|hit| semantic_score(hit.distance)),
        };
        Ok(best_score.is_some_and(|score| {
            let score = f64::from(score);
            baseline.is_close(score, score - dot(query_vector, average_passage))
        }))
    }

    /// Keep a baseline without measuring one.
    #[cfg(test)]
    pub(crate) fn keep_for_test(&self, vault_id: VaultId) {
        let baseline = Arc::new(Baseline {
            model: "test".to_string(),
            stamp: PassageStamp {
                passages: 1,
                newest: 1,
            },
            average_passage: None,
            score_limit: 0.0,
            lead_limit: 0.0,
        });
        lock(&self.baselines).insert(vault_id, baseline);
    }

    #[cfg(test)]
    pub(crate) fn kept_baseline(&self, vault_id: VaultId) -> Option<Arc<Baseline>> {
        lock(&self.baselines).get(&vault_id).cloned()
    }
}

impl Baseline {
    /// One pass over the Vault's default-surface vectors.
    fn measure(
        cache: &SqliteCache,
        conn: &Connection,
        vault_id: VaultId,
        stamp: PassageStamp,
        probes: &Probes,
    ) -> Result<Self, String> {
        let mut passages = 0_u32;
        let mut sum: Vec<f32> = Vec::new();
        let mut best = vec![f64::NEG_INFINITY; probes.vectors.len()];
        cache.for_each_default_vector(conn, vault_id, |vector| {
            sum.resize(vector.len(), 0.0);
            for (total, value) in sum.iter_mut().zip(vector) {
                *total += value;
            }
            for (best, probe) in best.iter_mut().zip(&probes.vectors) {
                *best = best.max(dot(probe, vector));
            }
            passages += 1;
        })?;
        let average_passage = (passages > 0).then(|| {
            sum.iter()
                .map(|total| total / passages as f32)
                .collect::<Vec<_>>()
        });
        let leads = match &average_passage {
            Some(average) => best
                .iter()
                .zip(&probes.vectors)
                .map(|(best, probe)| best - dot(probe, average))
                .collect(),
            None => Vec::new(),
        };
        Ok(Self {
            model: probes.model.clone(),
            stamp,
            average_passage,
            score_limit: upper_limit(&best, SCORE_DEVIATIONS),
            lead_limit: upper_limit(&leads, LEAD_DEVIATIONS),
        })
    }

    /// A match is close when either measure clears what meaningless text
    /// reaches. The score settles a Vault of one or two notes, where the best
    /// passage is most of the average and no lead is possible.
    ///
    /// A score of zero is never close: scores stop at zero, so the real one
    /// may be lower, and the lead worked out from it too high.
    fn is_close(&self, score: f64, lead: f64) -> bool {
        if score <= 0.0 {
            return false;
        }
        score > self.score_limit + ROUNDING || lead > self.lead_limit + ROUNDING
    }
}

/// The values' mean plus `deviations` of their (population) standard
/// deviation.
fn upper_limit(values: &[f64], deviations: f64) -> f64 {
    let count = values.len() as f64;
    let mean = values.iter().sum::<f64>() / count;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / count;
    mean + deviations * variance.sqrt()
}

/// Eight running sums, which the compiler turns into one instruction. A
/// single one must be added up in order, several times slower, and a baseline
/// takes sixteen of these for every passage.
fn dot(left: &[f32], right: &[f32]) -> f64 {
    let ((left, left_rest), (right, right_rest)) = (left.as_chunks::<8>(), right.as_chunks::<8>());
    let mut sums = [0.0_f32; 8];
    for (left, right) in left.iter().zip(right) {
        for lane in 0..8 {
            sums[lane] += left[lane] * right[lane];
        }
    }
    let rest = left_rest.iter().zip(right_rest).map(|(l, r)| l * r);
    f64::from(sums.iter().sum::<f32>() + rest.sum::<f32>())
}

#[cfg(test)]
mod tests {
    use super::{Baseline, PassageStamp, dot, upper_limit};

    #[test]
    fn a_limit_is_the_mean_plus_population_deviations() {
        // Mean 2, population standard deviation 1.
        assert!((upper_limit(&[1.0, 3.0, 1.0, 3.0], 2.5) - 4.5).abs() < 1e-9);
    }

    #[test]
    fn a_dot_product_covers_every_number() {
        let left: Vec<f32> = (1..=11_u8).map(f32::from).collect();
        assert_eq!(dot(&left, &[2.0; 11]), 132.0);
    }

    #[test]
    fn a_match_is_close_when_either_measure_clears_its_limit() {
        let baseline = Baseline {
            model: "test".to_string(),
            stamp: PassageStamp {
                passages: 1,
                newest: 1,
            },
            average_passage: None,
            score_limit: 0.35,
            lead_limit: 0.11,
        };
        assert!(!baseline.is_close(0.35, 0.11), "at both limits");
        assert!(baseline.is_close(0.36, 0.0), "a one-note Vault has no lead");
        assert!(baseline.is_close(0.30, 0.15), "a low score that stands out");
        assert!(!baseline.is_close(0.30, 0.110_001), "rounding noise");
        assert!(!baseline.is_close(0.0, 0.2), "a score cut off at zero");
    }
}
