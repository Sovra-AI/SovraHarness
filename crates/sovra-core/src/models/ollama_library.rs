//! Dynamic Ollama library entries and pure PC hardware-fit estimation.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::ModelInfo;
use crate::training::HardwareInfo;

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// How comfortably a model is expected to fit on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardwareFit {
    FitsGpu,
    Comfortable,
    Tight,
    TooLarge,
    Unknown,
}

impl HardwareFit {
    pub const fn label(self) -> &'static str {
        match self {
            Self::FitsGpu => "Fast on graphics card",
            Self::Comfortable => "Runs well on this PC",
            Self::Tight => "Tight fit (may be slow)",
            Self::TooLarge => "Too large for this PC",
            Self::Unknown => "Size not listed",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::FitsGpu => "Fast on GPU",
            Self::Comfortable => "Runs well",
            Self::Tight => "Tight fit",
            Self::TooLarge => "Too large",
            Self::Unknown => "Unknown size",
        }
    }

    pub const fn fits_pc(self) -> bool {
        matches!(self, Self::FitsGpu | Self::Comfortable | Self::Tight)
    }
}

/// One model family from Ollama's public library (`https://ollama.com/library`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OllamaLibraryModel {
    pub name: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub sizes: Vec<String>,
}

impl OllamaLibraryModel {
    pub fn is_embedding_only(&self) -> bool {
        self.capabilities.iter().any(|c| c == "embedding")
            && !self
                .capabilities
                .iter()
                .any(|c| matches!(c.as_str(), "tools" | "thinking" | "vision"))
    }

    pub fn is_decision_only(&self) -> bool {
        self.capabilities.iter().any(|c| c == "decision")
            && !self
                .capabilities
                .iter()
                .any(|c| matches!(c.as_str(), "tools" | "thinking" | "completion"))
    }

    pub fn is_chat_candidate(&self) -> bool {
        !self.is_embedding_only() && !self.is_decision_only()
    }
}

/// One downloadable tag variant inside an [`OllamaDownloadEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaDownloadVariant {
    pub tag: String,
    pub size_label: String,
    pub estimated_disk_bytes: Option<u64>,
    pub estimated_memory_bytes: Option<u64>,
    pub fit: HardwareFit,
    pub installed: bool,
}

/// A library model prepared for display against this PC and installed models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaDownloadEntry {
    pub name: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub variants: Vec<OllamaDownloadVariant>,
}

/// Live state of Ollama's public model library cache.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OllamaLibraryState {
    pub models: Vec<OllamaLibraryModel>,
    pub fetched_at: u64,
    pub loading: bool,
    pub cached: bool,
    pub error: Option<String>,
}

impl OllamaLibraryState {
    /// Filters Ollama's live library for display, computing PC fit and marking
    /// any variants already installed on the selected local Ollama server.
    pub fn matching(
        &self,
        query: &str,
        only_fits: bool,
        chat_only: bool,
        hardware: Option<&HardwareInfo>,
        installed_ids: &BTreeSet<String>,
    ) -> Vec<OllamaDownloadEntry> {
        let words: Vec<_> = query
            .split_whitespace()
            .map(crate::text_search::Needle::new)
            .collect();
        let has_hardware = hardware.is_some_and(|h| h.memory_total_bytes > 0);
        let mut entries = Vec::new();
        for model in &self.models {
            if chat_only && !model.is_chat_candidate() {
                continue;
            }
            if !words.iter().all(|word| {
                word.found_in(&model.name)
                    || word.found_in(&model.description)
                    || model.capabilities.iter().any(|cap| word.found_in(cap))
                    || model.sizes.iter().any(|size| word.found_in(size))
            }) {
                continue;
            }
            let raw_sizes: Vec<(&str, String)> = if model.sizes.is_empty() {
                vec![("default", model.name.clone())]
            } else {
                model
                    .sizes
                    .iter()
                    .map(|size| (size.as_str(), format!("{}:{size}", model.name)))
                    .collect()
            };
            let mut variants = Vec::with_capacity(raw_sizes.len());
            for (size_label, tag) in raw_sizes {
                let (estimated_disk_bytes, estimated_memory_bytes) =
                    match estimate_size_bytes(size_label) {
                        Some((disk, mem)) => (Some(disk), Some(mem)),
                        None => (None, None),
                    };
                let fit = match (estimated_memory_bytes, hardware) {
                    (Some(mem), Some(hw)) => hardware_fit_for_memory(mem, hw),
                    _ => HardwareFit::Unknown,
                };
                let installed = is_variant_installed(&model.name, size_label, &tag, installed_ids);
                if only_fits && has_hardware && !fit.fits_pc() && !installed {
                    continue;
                }
                variants.push(OllamaDownloadVariant {
                    tag,
                    size_label: size_label.to_owned(),
                    estimated_disk_bytes,
                    estimated_memory_bytes,
                    fit,
                    installed,
                });
            }
            if variants.is_empty() {
                continue;
            }
            entries.push(OllamaDownloadEntry {
                name: model.name.clone(),
                description: model.description.clone(),
                capabilities: model.capabilities.clone(),
                variants,
            });
        }
        entries
    }
}

fn is_variant_installed(
    name: &str,
    size_label: &str,
    tag: &str,
    installed_ids: &BTreeSet<String>,
) -> bool {
    let lower_tag = tag.to_ascii_lowercase();
    let lower_default = format!("{name}:latest").to_ascii_lowercase();
    let lower_prefix = format!("{name}:{size_label}").to_ascii_lowercase();
    installed_ids.iter().any(|id| {
        let lower_id = id.to_ascii_lowercase();
        lower_id == lower_tag
            || (size_label == "default" && lower_id == lower_default)
            || lower_id == format!("{lower_tag}:latest")
            || (size_label != "default" && lower_id == lower_prefix)
    })
}

/// Estimates `(disk_bytes, memory_bytes)` for a typical `Q4_K_M` Ollama size tag.
/// Handles `Nm` (`270m`), `Nb` (`8b`, `3.8b`), Gemma `eNb` (`e4b`), and `MoE` `NxMb` (`8x7b`).
pub fn estimate_size_bytes(size_label: &str) -> Option<(u64, u64)> {
    let label = size_label.trim().to_ascii_lowercase();
    if label.is_empty() || label == "default" {
        return None;
    }
    if let Some((count_str, expert_str)) = label.split_once('x') {
        let count = count_str.parse::<f64>().ok()?;
        let expert_b = expert_str.strip_suffix('b')?.parse::<f64>().ok()?;
        let total_b = count * expert_b;
        if !total_b.is_finite() || total_b <= 0.0 {
            return None;
        }
        let disk = float_to_bytes(total_b * 1_000_000_000.0 * 0.50);
        let mem = disk.saturating_add(2 * GIB + 512 * MIB);
        return Some((disk, mem));
    }
    if let Some(num) = label.strip_suffix('m') {
        let millions = num.parse::<f64>().ok()?;
        if !millions.is_finite() || millions <= 0.0 {
            return None;
        }
        let disk = float_to_bytes(millions * 1_000_000.0 * 0.65);
        let mem = disk.saturating_add(512 * MIB);
        return Some((disk, mem));
    }
    let (effective, num) = match label.strip_prefix('e') {
        Some(rest) => (true, rest.strip_suffix('b')?),
        None => (false, label.strip_suffix('b')?),
    };
    let billions = num.parse::<f64>().ok()?;
    if !billions.is_finite() || billions <= 0.0 {
        return None;
    }
    let total_b = if effective { billions * 2.0 } else { billions };
    let disk = float_to_bytes(total_b * 1_000_000_000.0 * 0.65);
    let overhead = if total_b <= 4.0 {
        GIB
    } else if total_b <= 16.0 {
        GIB + 512 * MIB
    } else if total_b <= 40.0 {
        2 * GIB + 512 * MIB
    } else {
        4 * GIB
    };
    Some((disk, disk.saturating_add(overhead)))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "bounded positive byte estimate"
)]
fn float_to_bytes(value: f64) -> u64 {
    const MAX_ESTIMATE_BYTES: f64 = 1_125_899_906_842_624.0; // 1 PiB
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.round().min(MAX_ESTIMATE_BYTES) as u64
    }
}

/// Evaluates whether a model needing `memory_needed_bytes` fits `hardware`.
pub fn hardware_fit_for_memory(memory_needed_bytes: u64, hardware: &HardwareInfo) -> HardwareFit {
    if memory_needed_bytes == 0 || hardware.memory_total_bytes == 0 {
        return HardwareFit::Unknown;
    }
    let total = hardware.memory_total_bytes;
    let apple_silicon =
        hardware.arch == "aarch64" && hardware.os.to_ascii_lowercase().contains("mac");
    if apple_silicon {
        return if memory_needed_bytes <= total.saturating_mul(65) / 100 {
            HardwareFit::FitsGpu
        } else if memory_needed_bytes <= total.saturating_mul(80) / 100 {
            HardwareFit::Comfortable
        } else if memory_needed_bytes <= total.saturating_mul(92) / 100 {
            HardwareFit::Tight
        } else {
            HardwareFit::TooLarge
        };
    }
    if hardware.gpu_memory_bytes > 0
        && memory_needed_bytes <= hardware.gpu_memory_bytes.saturating_mul(90) / 100
    {
        return HardwareFit::FitsGpu;
    }
    if memory_needed_bytes <= total.saturating_mul(75) / 100 {
        HardwareFit::Comfortable
    } else if memory_needed_bytes <= total.saturating_mul(92) / 100 {
        HardwareFit::Tight
    } else {
        HardwareFit::TooLarge
    }
}

/// Evaluates how comfortably an installed Ollama model fits this PC, preferring
/// its actual on-disk size reported by Ollama.
pub fn installed_model_fit(model: &ModelInfo, hardware: &HardwareInfo) -> HardwareFit {
    if let Some(size_bytes) = model.size_bytes.filter(|size| *size > 0) {
        let overhead = (size_bytes / 5).max(512 * MIB);
        return hardware_fit_for_memory(size_bytes.saturating_add(overhead), hardware);
    }
    let Some((_, mem)) = model
        .parameter_size
        .as_deref()
        .and_then(estimate_size_bytes)
    else {
        return HardwareFit::Unknown;
    };
    hardware_fit_for_memory(mem, hardware)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pc(ram_gib: u64, vram_gib: u64) -> HardwareInfo {
        HardwareInfo {
            os: "Linux".into(),
            arch: "x86_64".into(),
            memory_total_bytes: ram_gib * GIB,
            gpu_memory_bytes: vram_gib * GIB,
            ..HardwareInfo::default()
        }
    }

    fn mac(ram_gib: u64) -> HardwareInfo {
        HardwareInfo {
            os: "macOS 15".into(),
            arch: "aarch64".into(),
            memory_total_bytes: ram_gib * GIB,
            ..HardwareInfo::default()
        }
    }

    #[test]
    fn size_estimation_covers_dense_million_effective_and_moe_tags() {
        let (d_small, m_small) = estimate_size_bytes("270m").unwrap();
        assert!(d_small < 250 * MIB && m_small > d_small);
        let (d_8b, m_8b) = estimate_size_bytes("8b").unwrap();
        assert!((4 * GIB..=6 * GIB).contains(&d_8b));
        assert!(m_8b > d_8b);
        let (d_e4b, _) = estimate_size_bytes("e4b").unwrap();
        assert!((4 * GIB..=6 * GIB).contains(&d_e4b));
        let (d_moe, _) = estimate_size_bytes("8x7b").unwrap();
        assert!((24 * GIB..=28 * GIB).contains(&d_moe));
        assert_eq!(estimate_size_bytes("default"), None);
        assert_eq!(estimate_size_bytes("latest"), None);
    }

    #[test]
    fn hardware_fit_matches_desktop_laptop_and_apple_silicon() {
        let desktop = pc(60, 11);
        let fit = |tag: &str, hw: &HardwareInfo| {
            hardware_fit_for_memory(estimate_size_bytes(tag).unwrap().1, hw)
        };
        assert_eq!(fit("8b", &desktop), HardwareFit::FitsGpu);
        assert_eq!(fit("30b", &desktop), HardwareFit::Comfortable);
        assert_eq!(fit("70b", &desktop), HardwareFit::Tight);
        assert_eq!(fit("235b", &desktop), HardwareFit::TooLarge);
        assert_eq!(fit("671b", &desktop), HardwareFit::TooLarge);

        let laptop = pc(16, 0);
        assert_eq!(fit("8b", &laptop), HardwareFit::Comfortable);
        assert_eq!(fit("14b", &laptop), HardwareFit::Comfortable);
        assert_eq!(fit("30b", &laptop), HardwareFit::TooLarge);

        let apple = mac(32);
        assert_eq!(fit("14b", &apple), HardwareFit::FitsGpu);
        assert_eq!(fit("32b", &apple), HardwareFit::Comfortable);
        assert_eq!(fit("70b", &apple), HardwareFit::TooLarge);

        let unknown = HardwareInfo::default();
        assert_eq!(fit("8b", &unknown), HardwareFit::Unknown);
    }

    #[test]
    fn installed_models_use_real_size_bytes_when_known() {
        let desktop = pc(60, 11);
        let qwen7 = ModelInfo {
            id: "qwen2.5-coder:7b".into(),
            size_bytes: Some(4_683_087_561),
            ..ModelInfo::default()
        };
        assert_eq!(installed_model_fit(&qwen7, &desktop), HardwareFit::FitsGpu);

        let qwen30 = ModelInfo {
            id: "qwen3-coder:30b".into(),
            size_bytes: Some(18_556_700_761),
            ..ModelInfo::default()
        };
        assert_eq!(
            installed_model_fit(&qwen30, &desktop),
            HardwareFit::Comfortable
        );
    }

    #[test]
    fn matching_filters_by_query_chat_only_hardware_fit_and_installed() {
        let library = OllamaLibraryState {
            models: vec![
                OllamaLibraryModel {
                    name: "qwen3".into(),
                    description: "General model".into(),
                    capabilities: vec!["tools".into(), "thinking".into()],
                    sizes: vec!["8b".into(), "30b".into(), "235b".into()],
                },
                OllamaLibraryModel {
                    name: "nomic-embed-text".into(),
                    description: "Embedding model".into(),
                    capabilities: vec!["embedding".into()],
                    sizes: vec![],
                },
            ],
            ..OllamaLibraryState::default()
        };
        let desktop = pc(60, 11);
        let installed = BTreeSet::from(["qwen3:8b".to_owned()]);
        let filtered = library.matching("", true, true, Some(&desktop), &installed);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "qwen3");
        assert_eq!(filtered[0].variants.len(), 2);
        assert!(filtered[0].variants[0].installed);
        assert_eq!(filtered[0].variants[0].fit, HardwareFit::FitsGpu);
        assert_eq!(filtered[0].variants[1].fit, HardwareFit::Comfortable);

        let unfiltered = library.matching("", false, false, Some(&desktop), &installed);
        assert_eq!(unfiltered.len(), 2);
        assert_eq!(unfiltered[0].variants.len(), 3);
        assert_eq!(unfiltered[0].variants[2].fit, HardwareFit::TooLarge);
    }
}
