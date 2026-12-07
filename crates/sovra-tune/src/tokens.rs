//! The model's tokenizer, and lessons turned into the pieces of text it reads.

use std::path::Path;

use sovra_core::training::tune::{
    ChatTurn, DecoderShape, Lesson, Speaker, TURN_END, conversation, neutralise, turn_closing,
};
use tokenizers::Tokenizer;

use crate::read_failed;

/// Largest `tokenizer.json` read. The listed models' are 2 and 7 MB.
const MAX_TOKENIZER_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct Tokens {
    tokenizer: Tokenizer,
    /// Pieces that end a reply.
    pub(crate) stops: Vec<u32>,
}

/// One lesson as pieces of text, with the positions the model learns from: the
/// answer's, each predicting the piece after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Encoded {
    pub(crate) tokens: Vec<u32>,
    pub(crate) positions: Vec<u32>,
    pub(crate) targets: Vec<u32>,
}

impl Tokens {
    pub(crate) fn load(
        path: &Path,
        shape: &DecoderShape,
    ) -> Result<Self, sovra_core::training::tune::TuneError> {
        let size = std::fs::metadata(path).map_err(read_failed)?.len();
        if size > MAX_TOKENIZER_BYTES {
            return Err(sovra_core::training::tune::TuneError::UnreadableModel);
        }
        let tokenizer = Tokenizer::from_file(path).map_err(read_failed)?;
        Self::from_tokenizer(tokenizer, shape)
    }

    pub(crate) fn from_tokenizer(
        tokenizer: Tokenizer,
        shape: &DecoderShape,
    ) -> Result<Self, sovra_core::training::tune::TuneError> {
        let end = tokenizer
            .token_to_id(TURN_END)
            .ok_or(sovra_core::training::tune::TuneError::UnreadableModel)?;
        let mut stops = vec![end];
        stops.extend(tokenizer.token_to_id("<|endoftext|>"));
        // Every piece the tokenizer can produce must have a row in the model.
        if tokenizer.get_vocab_size(true) > shape.vocab_size as usize {
            return Err(sovra_core::training::tune::TuneError::UnreadableModel);
        }
        Ok(Self { tokenizer, stops })
    }

    pub(crate) fn encode(
        &self,
        text: &str,
    ) -> Result<Vec<u32>, sovra_core::training::tune::TuneError> {
        self.tokenizer
            .encode(text, false)
            .map(|encoding| encoding.get_ids().to_vec())
            .map_err(crate::step_failed)
    }

    pub(crate) fn decode(&self, ids: &[u32]) -> String {
        self.tokenizer.decode(ids, true).unwrap_or_default()
    }

    /// A lesson as one exchange in the chat layout, cut to `limit` pieces. `None`
    /// when nothing of the answer fits.
    pub(crate) fn lesson(
        &self,
        system: &str,
        lesson: &Lesson,
        limit: usize,
    ) -> Result<Option<Encoded>, sovra_core::training::tune::TuneError> {
        let question = ChatTurn {
            speaker: Speaker::Person,
            text: lesson.question.clone(),
        };
        let mut tokens = self.encode(&conversation(system, &[question]))?;
        let prompt = tokens.len();
        let answer = format!("{}{}", neutralise(&lesson.answer), turn_closing());
        tokens.extend(self.encode(&answer)?);
        tokens.truncate(limit);
        if tokens.len() <= prompt {
            return Ok(None);
        }
        let positions: Vec<u32> = (prompt - 1..tokens.len() - 1)
            .map(|position| u32::try_from(position).unwrap_or(u32::MAX))
            .collect();
        let targets = tokens[prompt..].to_vec();
        Ok(Some(Encoded {
            tokens,
            positions,
            targets,
        }))
    }
}
