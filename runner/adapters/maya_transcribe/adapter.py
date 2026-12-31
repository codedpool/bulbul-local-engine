# SPDX-License-Identifier: GPL-3.0-only
"""Maya Transcribe for Hindi and Hinglish. Uses the Transformers environment.

https://huggingface.co/maya-research/maya-transcribe
"""
import torch
from transformers import AutoModelForMultimodalLM, AutoProcessor


def load(model_dir, device):
    options = dict(local_files_only=True, trust_remote_code=False)
    processor = AutoProcessor.from_pretrained(model_dir, **options)
    model = AutoModelForMultimodalLM.from_pretrained(
        model_dir, dtype=torch.float32, **options
    ).to(device).eval()
    return processor, model


@torch.inference_mode()
def transcribe(state, samples, language):
    processor, model = state
    # The model expects Hindi even for code-switched speech.
    inputs = processor.apply_transcription_request(
        audio=samples, language="Hindi", prompt="style: mixed"
    ).to(model.device, model.dtype)
    tokens = model.generate(**inputs, max_new_tokens=512, do_sample=False)
    generated = tokens[:, inputs["input_ids"].shape[1]:]
    return processor.decode(generated, return_format="transcription_only")[0]
