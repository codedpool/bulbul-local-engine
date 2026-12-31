# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Speech models that load with the transformers ASR pipeline: CTC models such
as wav2vec2, Whisper fine-tunes and other sequence-to-sequence models.

Only the files already in the model folder are used, and no code from the model
repository is run.

https://github.com/huggingface/transformers/blob/v5.27.1/src/transformers/pipelines/automatic_speech_recognition.py
"""
from transformers import pipeline


def load(model_dir, device):
    return pipeline("automatic-speech-recognition", model=model_dir, device=device,
                    trust_remote_code=False)


def transcribe(model, samples, language):
    """`samples`: float32 numpy array, 16 kHz mono."""
    kwargs = {}
    config = getattr(model.model, "generation_config", None)
    # Only multilingual Whisper takes a language.
    if language and getattr(config, "lang_to_id", None):
        kwargs["generate_kwargs"] = {"language": language, "task": "transcribe"}
    return model({"raw": samples, "sampling_rate": 16000}, **kwargs)["text"]
