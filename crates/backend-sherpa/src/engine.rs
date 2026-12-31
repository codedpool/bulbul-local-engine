// SPDX-License-Identifier: GPL-3.0-only
// Copyright (c) 2026 Romanch Roshan Singh

//! The sherpa-onnx engine behind the [`Transcriber`] trait.

use bulbul_engine_core::{
    Audio, Error, LoadSpec, ModelKind, Result, TranscribeOptions, Transcriber, Transcript,
};
use sherpa_onnx::{
    OfflineCanaryModelConfig, OfflineCohereTranscribeModelConfig, OfflineDolphinModelConfig,
    OfflineFireRedAsrCtcModelConfig, OfflineFireRedAsrModelConfig, OfflineFunASRNanoModelConfig,
    OfflineMedAsrCtcModelConfig, OfflineModelConfig, OfflineMoonshineModelConfig,
    OfflineNemoEncDecCtcModelConfig, OfflineOmnilingualAsrCtcModelConfig,
    OfflineParaformerModelConfig, OfflineQwen3ASRModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OfflineTdnnModelConfig,
    OfflineTransducerModelConfig, OfflineW2vBertCtcModelConfig, OfflineWenetCtcModelConfig,
    OfflineWhisperModelConfig, OfflineZipformerCtcModelConfig,
};

pub struct SherpaTranscriber {
    recognizer: Option<OfflineRecognizer>,
    spec: Option<LoadSpec>,
    /// The language the current SenseVoice recognizer was built for.
    built_language: Option<String>,
    beam: u8,
}

// Shared language tokens of the multilingual Whisper checkpoints. Sherpa
// terminates the process for unknown codes, including regional app tags.
fn whisper_language(tag: Option<&str>) -> Option<&str> {
    const CODES: &[&str] = &[
        "af", "am", "ar", "as", "az", "ba", "be", "bg", "bn", "bo", "br", "bs",
        "ca", "cs", "cy", "da", "de", "el", "en", "es", "et", "eu", "fa", "fi",
        "fo", "fr", "gl", "gu", "ha", "haw", "he", "hi", "hr", "ht", "hu", "hy",
        "id", "is", "it", "ja", "jw", "ka", "kk", "km", "kn", "ko", "la", "lb",
        "ln", "lo", "lt", "lv", "mg", "mi", "mk", "ml", "mn", "mr", "ms", "mt",
        "my", "ne", "nl", "nn", "no", "oc", "pa", "pl", "ps", "pt", "ro", "ru",
        "sa", "sd", "si", "sk", "sl", "sn", "so", "sq", "sr", "su", "sv", "sw",
        "ta", "te", "tg", "th", "tk", "tl", "tr", "tt", "uk", "ur", "uz", "vi",
        "yi", "yo", "zh",
    ];
    tag.filter(|code| CODES.contains(code))
}

/// What SenseVoice can be told to expect; anything else means "detect it".
const SENSE_VOICE_LANGUAGES: &[&str] = &["zh", "en", "ja", "ko", "yue"];
/// What Cohere Transcribe understands. It has no detection of its own.
const COHERE_LANGUAGES: &[&str] =
    &["ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"];

// Sherpa's EncodeHotwords accepts space-separated token pieces beginning
// with U+2581. Catalog transducers ship tokens.txt without a BPE vocabulary.
fn encode_hotwords(spec: &LoadSpec, entries: &[String]) -> Result<String> {
    if !matches!(spec.kind, ModelKind::Transducer | ModelKind::ZipformerTransducer) {
        return Err(Error::Unsupported("this decoder does not support hotwords".into()));
    }
    if entries.len() > 256 || entries.iter().any(|s| s.trim().is_empty() || s.len() > 128
        || s.contains(['/', ':', '▁']) || s.chars().any(char::is_control)) {
        return Err(Error::Unsupported("invalid hotwords or dictionary too large".into()));
    }
    let path = spec.path("tokens")?;
    let table = std::fs::read_to_string(path).map_err(|e| Error::Engine(e.to_string()))?;
    let tokens: std::collections::HashSet<_> = table.lines()
        .filter_map(|line| line.split_whitespace().next()).filter(|t| !t.starts_with('<')).collect();
    let mut phrases = Vec::new();
    for entry in entries {
        let mut pieces = Vec::new();
        for word in entry.split_whitespace() {
            let marked = format!("▁{word}");
            let mut rest = marked.as_str();
            while !rest.is_empty() {
                let piece = rest.char_indices().rev().map(|(i,c)| &rest[..i+c.len_utf8()])
                    .find_map(|s| tokens.get(s).copied())
                    .ok_or_else(|| Error::Unsupported("dictionary entry outside model vocabulary".into()))?;
                pieces.push(piece);
                rest = &rest[piece.len()..];
            }
        }
        phrases.push(pieces.join(" "));
    }
    Ok(phrases.join("/"))
}

impl SherpaTranscriber {
    pub fn new() -> Self {
        SherpaTranscriber { recognizer: None, spec: None, built_language: None, beam: 1 }
    }

    fn build(spec: &LoadSpec, language: Option<&str>, beam: u8) -> Result<OfflineRecognizer> {
        let mut cfg = recognizer_config(spec, language)?;
        if beam > 1 {
            cfg.decoding_method = Some("modified_beam_search".into());
            cfg.max_active_paths = i32::from(beam);
            cfg.hotwords_score = 2.0;
        }
        OfflineRecognizer::create(&cfg).ok_or_else(|| {
            Error::Engine(format!(
                "the engine couldn't load {}. The model files may be damaged or incomplete.",
                spec.model_id
            ))
        })
    }
}

impl Transcriber for SherpaTranscriber {
    fn load(&mut self, spec: &LoadSpec) -> Result<()> {
        // Free the old model first so two big models are never in memory at once.
        self.unload();
        let recognizer = Self::build(spec, None, 1)?;
        self.recognizer = Some(recognizer);
        self.spec = Some(spec.clone());
        self.built_language = None;
        Ok(())
    }

    fn loaded_model(&self) -> Option<&str> {
        self.spec.as_ref().map(|s| s.model_id.as_str())
    }

    fn transcribe(&mut self, audio: &Audio, opts: &TranscribeOptions) -> Result<Transcript> {
        let spec = self.spec.clone().ok_or(Error::NotLoaded)?;
        let language = if spec.kind == ModelKind::Whisper {
            whisper_language(opts.language.as_deref())
        } else {
            opts.language.as_deref()
        };

        let dictionary = !opts.hotwords.is_empty();
        let beam = match opts.beam {
            Some(width @ 2..=8) if matches!(spec.kind, ModelKind::Transducer | ModelKind::ZipformerTransducer) => width,
            _ if dictionary => 4,
            _ => 1,
        };
        let phrases = if dictionary { encode_hotwords(&spec, &opts.hotwords)? } else { String::new() };
        // SenseVoice takes its language when it's built, so a change of
        // language means rebuilding.
        if beam != self.beam || self.recognizer.is_none()
            || (spec.kind == ModelKind::SenseVoice && opts.language != self.built_language) {
            self.recognizer = None;
            self.recognizer = Some(Self::build(&spec, language, beam)?);
            self.beam = beam;
            self.built_language = opts.language.clone();
        }
        let recognizer = self.recognizer.as_ref().ok_or(Error::NotLoaded)?;

        // The engine has already cut long recordings to the model's limit.
        let stream = if dictionary {
            recognizer.create_stream_with_hotwords(&phrases)
        } else {
            recognizer.create_stream()
        };
        match spec.kind {
            // An empty string asks Whisper to detect the language.
            ModelKind::Whisper => stream.set_option("language", language.unwrap_or("")),
            ModelKind::CohereTranscribe => {
                // Without a language it returns nothing, so English stands in.
                let language = language.unwrap_or("en");
                if !COHERE_LANGUAGES.contains(&language) {
                    return Err(Error::Unsupported(format!("this model doesn't understand \"{language}\"")));
                }
                stream.set_option("language", language);
            }
            // Same language in and out: transcribe, don't translate.
            ModelKind::Canary => {
                if let Some(language) = language {
                    stream.set_option("src_lang", language);
                    stream.set_option("tgt_lang", language);
                }
            }
            _ => {}
        }
        stream.accept_waveform(audio.sample_rate as i32, &audio.samples);
        recognizer.decode(&stream);
        let text = stream.get_result().map(|r| r.text.trim().to_string()).unwrap_or_default();
        Ok(Transcript { text, language: language.map(str::to_owned) })
    }

    fn unload(&mut self) {
        self.recognizer = None;
        self.spec = None;
        self.beam = 1;
        self.built_language = None;
    }
}

/// Threads to use when the app doesn't say: a few, never all of them, so a
/// dictation doesn't make the rest of the computer crawl.
fn default_threads() -> i32 {
    std::thread::available_parallelism().map(|n| n.get().clamp(1, 4) as i32).unwrap_or(2)
}

/// Turns a model description into the engine's own configuration.
pub fn recognizer_config(spec: &LoadSpec, language: Option<&str>) -> Result<OfflineRecognizerConfig> {
    let path = |role: &str| -> Result<String> { Ok(spec.path(role)?.to_string_lossy().into_owned()) };

    let mut model = OfflineModelConfig {
        num_threads: spec.num_threads.map(|n| n.clamp(1, 16) as i32).unwrap_or_else(default_threads),
        debug: false,
        ..Default::default()
    };

    match spec.kind {
        ModelKind::Whisper => {
            model.whisper = OfflineWhisperModelConfig {
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
                task: Some("transcribe".into()),
                ..Default::default()
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Transducer | ModelKind::ZipformerTransducer | ModelKind::TinyAsr | ModelKind::SraVaani => {
            model.transducer = OfflineTransducerModelConfig {
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
                joiner: Some(path("joiner")?),
            };
            model.tokens = Some(path("tokens")?);
            // NeMo transducers need saying; the others are read from the file.
            if matches!(spec.kind, ModelKind::Transducer | ModelKind::SraVaani) {
                model.model_type = Some("nemo_transducer".into());
            }
        }
        ModelKind::NemoCtc => {
            model.nemo_ctc = OfflineNemoEncDecCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Moonshine => {
            model.moonshine = OfflineMoonshineModelConfig {
                encoder: Some(path("encoder")?),
                merged_decoder: Some(path("merged_decoder")?),
                ..Default::default()
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Qwen3Asr => {
            model.qwen3_asr = OfflineQwen3ASRModelConfig {
                conv_frontend: Some(path("conv_frontend")?),
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
                tokenizer: Some(path("tokenizer")?),
                ..Default::default()
            };
        }
        ModelKind::OmnilingualCtc => {
            model.omnilingual = OfflineOmnilingualAsrCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Paraformer => {
            model.paraformer = OfflineParaformerModelConfig { model: Some(path("model")?), ..Default::default() };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::SenseVoice => {
            let language = language.filter(|l| SENSE_VOICE_LANGUAGES.contains(l)).unwrap_or("auto");
            model.sense_voice = OfflineSenseVoiceModelConfig {
                model: Some(path("model")?),
                language: Some(language.into()),
                use_itn: true,
                ..Default::default()
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::FunasrNano => {
            // The crate's defaults are zeroes the library rejects, so these
            // are the library's own defaults.
            model.funasr_nano = OfflineFunASRNanoModelConfig {
                encoder_adaptor: Some(path("encoder_adaptor")?),
                llm: Some(path("llm")?),
                embedding: Some(path("embedding")?),
                tokenizer: Some(path("tokenizer")?),
                system_prompt: Some("You are a helpful assistant.".into()),
                user_prompt: Some("语音转写：".into()),
                max_new_tokens: 512,
                temperature: 1e-6,
                top_p: 0.8,
                seed: 42,
                itn: 1,
                ..Default::default()
            };
        }
        ModelKind::FireRedAsr => {
            model.fire_red_asr = OfflineFireRedAsrModelConfig {
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::FireRedAsrCtc => {
            model.fire_red_asr_ctc = OfflineFireRedAsrCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Dolphin => {
            model.dolphin = OfflineDolphinModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Canary => {
            model.canary = OfflineCanaryModelConfig {
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
                src_lang: Some("en".into()),
                tgt_lang: Some("en".into()),
                use_pnc: true,
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::CohereTranscribe => {
            model.cohere_transcribe = OfflineCohereTranscribeModelConfig {
                encoder: Some(path("encoder")?),
                decoder: Some(path("decoder")?),
                use_punct: true,
                use_itn: true,
                ..Default::default()
            };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::MedasrCtc => {
            model.medasr = OfflineMedAsrCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::ZipformerCtc => {
            model.zipformer_ctc = OfflineZipformerCtcModelConfig { model: Some(path("model")?), ..Default::default() };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::WenetCtc => {
            model.wenet_ctc = OfflineWenetCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::Tdnn => {
            model.tdnn = OfflineTdnnModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::TelespeechCtc => {
            model.telespeech_ctc = Some(path("model")?);
            model.tokens = Some(path("tokens")?);
        }
        ModelKind::W2vBertCtc => {
            model.w2v_bert_ctc = OfflineW2vBertCtcModelConfig { model: Some(path("model")?) };
            model.tokens = Some(path("tokens")?);
        }
    }

    let mut config = OfflineRecognizerConfig { model_config: model, ..Default::default() };
    if spec.kind == ModelKind::SraVaani {
        config.feat_config.feature_dim = 128;
    }
    if matches!(spec.kind, ModelKind::TinyAsr | ModelKind::SraVaani) {
        config.decoding_method = Some("greedy_search".into());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whisper_falls_back_to_detection_for_app_tags() {
        for tag in ["hi-Latn", "auto", "en-IN", "", "hinglish", "xx", "en\0"] {
            assert_eq!(whisper_language(Some(tag)), None);
        }
        for tag in ["hi", "en", "kn"] {
            assert_eq!(whisper_language(Some(tag)), Some(tag));
        }
    }
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn spec(kind: ModelKind, roles: &[&str]) -> LoadSpec {
        LoadSpec {
            model_id: "m".into(),
            kind,
            paths: roles.iter().map(|r| (r.to_string(), PathBuf::from(format!("/store/m/{r}.bin")))).collect::<BTreeMap<_, _>>(),
            num_threads: Some(3),
        }
    }

    #[test]
    fn whisper_gets_its_files_and_task() {
        let cfg = recognizer_config(&spec(ModelKind::Whisper, &["encoder", "decoder", "tokens"]), Some("hi")).unwrap();
        let m = &cfg.model_config;
        assert_eq!(m.whisper.task.as_deref(), Some("transcribe"));
        assert!(m.whisper.encoder.as_deref().unwrap().ends_with("encoder.bin"));
        assert!(m.tokens.is_some());
        assert_eq!(m.num_threads, 3);
        assert!(!m.debug);
    }

    #[test]
    fn each_family_maps_to_its_own_config() {
        let t = recognizer_config(&spec(ModelKind::Transducer, &["encoder", "decoder", "joiner", "tokens"]), None).unwrap();
        assert!(t.model_config.transducer.joiner.is_some());
        assert_eq!(t.model_config.model_type.as_deref(), Some("nemo_transducer"));

        let c = recognizer_config(&spec(ModelKind::NemoCtc, &["model", "tokens"]), None).unwrap();
        assert!(c.model_config.nemo_ctc.model.is_some());

        let mo = recognizer_config(&spec(ModelKind::Moonshine, &["encoder", "merged_decoder", "tokens"]), None).unwrap();
        assert!(mo.model_config.moonshine.merged_decoder.is_some());

        let q = recognizer_config(&spec(ModelKind::Qwen3Asr, &["conv_frontend", "encoder", "decoder", "tokenizer"]), None).unwrap();
        assert!(q.model_config.qwen3_asr.tokenizer.is_some());
        assert!(q.model_config.tokens.is_none(), "Qwen3-ASR uses its tokenizer folder, not a tokens file");

        let o = recognizer_config(&spec(ModelKind::OmnilingualCtc, &["model", "tokens"]), None).unwrap();
        assert!(o.model_config.omnilingual.model.is_some());
    }

    #[test]
    fn a_missing_file_role_is_named_in_the_error() {
        let err = match recognizer_config(&spec(ModelKind::Transducer, &["encoder", "decoder", "tokens"]), None) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("should have failed"),
        };
        assert!(err.contains("joiner"), "{err}");
    }

    #[test]
    fn thread_counts_are_kept_sensible() {
        let mut s = spec(ModelKind::NemoCtc, &["model", "tokens"]);
        s.num_threads = Some(999);
        assert_eq!(recognizer_config(&s, None).unwrap().model_config.num_threads, 16);
        s.num_threads = Some(0);
        assert_eq!(recognizer_config(&s, None).unwrap().model_config.num_threads, 1);
        s.num_threads = None;
        let n = recognizer_config(&s, None).unwrap().model_config.num_threads;
        assert!((1..=4).contains(&n));
    }
}
