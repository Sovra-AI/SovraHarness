//! The real AI models a person can teach, pinned to exact files.
//!
//! The list is short and fixed on purpose. Each model is small enough to learn
//! on an ordinary computer's processor, is published under an open licence that
//! allows changing it, needs no program of its own, and is stored in formats that
//! hold only data (`safetensors` for the numbers, `tokenizer.json` for the
//! vocabulary). Every file is pinned to one revision with its size and SHA-256,
//! so a changed upload can never replace what was checked here.
//!
//! The person picks the model: Sovra does not choose one for them (owner
//! decision, 2026-11-11).

use serde::{Deserialize, Serialize};

/// One of the models on the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ModelKey {
    #[serde(rename = "smollm2-135m-instruct")]
    SmolSmall,
    #[serde(rename = "smollm2-360m-instruct")]
    SmolMedium,
    #[serde(rename = "qwen2.5-0.5b-instruct")]
    QwenHalf,
}

impl ModelKey {
    /// Smallest first.
    pub const ALL: [Self; 3] = [Self::SmolSmall, Self::SmolMedium, Self::QwenHalf];

    pub fn info(self) -> &'static CatalogueModel {
        match self {
            Self::SmolSmall => &SMOL_SMALL,
            Self::SmolMedium => &SMOL_MEDIUM,
            Self::QwenHalf => &QWEN_HALF,
        }
    }

    /// The folder name the model is kept under, and its name in saved files.
    pub fn slug(self) -> &'static str {
        match self {
            Self::SmolSmall => "smollm2-135m-instruct",
            Self::SmolMedium => "smollm2-360m-instruct",
            Self::QwenHalf => "qwen2.5-0.5b-instruct",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.slug() == slug)
    }
}

/// One file of a model: where it is in the publisher's repository, how big it
/// is, and its SHA-256 in lowercase hex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedFile {
    pub path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// A licence as the person reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueLicence {
    /// The SPDX identifier.
    pub id: &'static str,
    pub name: &'static str,
    /// What it means for teaching and sharing the model, in plain words. A
    /// summary, not legal advice.
    pub plain_words: &'static str,
    /// Where the full terms are.
    pub link: &'static str,
}

const APACHE: CatalogueLicence = CatalogueLicence {
    id: "apache-2.0",
    name: "Apache 2.0",
    plain_words: "An open licence: you may use it, teach it and share what you make, for any purpose, including at work. Keep its licence notice with anything you pass on.",
    link: "https://www.apache.org/licenses/LICENSE-2.0",
};

/// Everything Sovra knows about one model before it is downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogueModel {
    pub key: ModelKey,
    /// Plain words for the card's heading.
    pub title: &'static str,
    /// The model's real name and maker, for people who know them.
    pub real_name: &'static str,
    pub maker: &'static str,
    /// One sentence on what it is good for.
    pub summary: &'static str,
    /// The publisher's repository on Hugging Face.
    pub repository: &'static str,
    /// The full 40-character revision every file is fetched at.
    pub revision: &'static str,
    pub licence: CatalogueLicence,
    /// Values in the model. Used for memory and time estimates.
    pub parameters: u64,
    /// What the model is told about itself when no other instruction is given:
    /// its own default, copied from its chat template, so it behaves as its
    /// makers trained it.
    pub system_prompt: &'static str,
    /// The files fetched, and nothing else from the repository.
    pub files: &'static [PinnedFile],
}

/// Names of the files every model on the list has.
pub const CONFIG_FILE: &str = "config.json";
pub const TOKENIZER_FILE: &str = "tokenizer.json";
pub const WEIGHTS_FILE: &str = "model.safetensors";

const SMOL_SMALL: CatalogueModel = CatalogueModel {
    key: ModelKey::SmolSmall,
    title: "Small and quick",
    real_name: "SmolLM2 135M Instruct",
    maker: "Hugging Face",
    summary: "Learns in minutes on almost any computer. Good for picking up your style and words; its answers are simple.",
    repository: "HuggingFaceTB/SmolLM2-135M-Instruct",
    revision: "12fd25f77366fa6b3b4b768ec3050bf629380bac",
    licence: APACHE,
    parameters: 134_515_008,
    system_prompt: "You are a helpful AI assistant named SmolLM, trained by Hugging Face",
    files: &[
        PinnedFile {
            path: CONFIG_FILE,
            bytes: 861,
            sha256: "8eb740e8bbe4cff95ea7b4588d17a2432deb16e8075bc5828ff7ba9be94d982a",
        },
        PinnedFile {
            path: TOKENIZER_FILE,
            bytes: 2_104_556,
            sha256: "9ca9acddb6525a194ec8ac7a87f24fbba7232a9a15ffa1af0c1224fcd888e47c",
        },
        PinnedFile {
            path: WEIGHTS_FILE,
            bytes: 269_060_552,
            sha256: "5af571cbf074e6d21a03528d2330792e532ca608f24ac70a143f6b369968ab8c",
        },
    ],
};

const SMOL_MEDIUM: CatalogueModel = CatalogueModel {
    key: ModelKey::SmolMedium,
    title: "Balanced",
    real_name: "SmolLM2 360M Instruct",
    maker: "Hugging Face",
    summary: "A good balance: clearer answers than the small one, and still comfortable on most computers.",
    repository: "HuggingFaceTB/SmolLM2-360M-Instruct",
    revision: "a10cc1512eabd3dde888204e902eca88bddb4951",
    licence: APACHE,
    parameters: 361_821_120,
    system_prompt: "You are a helpful AI assistant named SmolLM, trained by Hugging Face",
    files: &[
        PinnedFile {
            path: CONFIG_FILE,
            bytes: 846,
            sha256: "224f72354f10d617a359cc82ad15a3c96e866b9b2ffadb81997eeea9e88e22ee",
        },
        PinnedFile {
            path: TOKENIZER_FILE,
            bytes: 2_104_556,
            sha256: "9ca9acddb6525a194ec8ac7a87f24fbba7232a9a15ffa1af0c1224fcd888e47c",
        },
        PinnedFile {
            path: WEIGHTS_FILE,
            bytes: 723_674_912,
            sha256: "e6bffe7435d7ddc10fd3b9a9efd429dafbacb1cb17015fb5562664e7532bf86e",
        },
    ],
};

const QWEN_HALF: CatalogueModel = CatalogueModel {
    key: ModelKey::QwenHalf,
    title: "Most capable",
    real_name: "Qwen2.5 0.5B Instruct",
    maker: "Alibaba Cloud (Qwen)",
    summary: "The best answers of the three and many languages. Takes longer to teach and needs more memory.",
    repository: "Qwen/Qwen2.5-0.5B-Instruct",
    revision: "7ae557604adf67be50417f59c2c2f167def9a775",
    licence: APACHE,
    parameters: 494_032_768,
    system_prompt: "You are Qwen, created by Alibaba Cloud. You are a helpful assistant.",
    files: &[
        PinnedFile {
            path: "LICENSE",
            bytes: 11_343,
            sha256: "832dd9e00a68dd83b3c3fb9f5588dad7dcf337a0db50f7d9483f310cd292e92e",
        },
        PinnedFile {
            path: CONFIG_FILE,
            bytes: 659,
            sha256: "18e18afcaccafade98daf13a54092927904649e1dd4eba8299ab717d5d94ff45",
        },
        PinnedFile {
            path: TOKENIZER_FILE,
            bytes: 7_031_645,
            sha256: "c0382117ea329cdf097041132f6d735924b697924d6f6fc3945713e96ce87539",
        },
        PinnedFile {
            path: WEIGHTS_FILE,
            bytes: 988_097_824,
            sha256: "fdf756fa7fcbe7404d5c60e26bff1a0c8b8aa1f72ced49e7dd0210fe288fb7fe",
        },
    ],
};

impl CatalogueModel {
    /// Bytes downloaded for this model.
    pub fn download_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    /// The address one file is fetched from: always the pinned revision.
    pub fn url(&self, file: &PinnedFile) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repository, self.revision, file.path
        )
    }

    /// The model's page, for a person who wants to read about it.
    pub fn page(&self) -> String {
        format!("https://huggingface.co/{}", self.repository)
    }
}
