# Official Voice plugin — upstream notices

The managed speech package uses these separately licensed upstream components:

| Component | License | Source |
| --- | --- | --- |
| sherpa-onnx 2.0.3 | Apache-2.0 | https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.3 |
| ONNX Runtime, supplied by sherpa | MIT | https://github.com/microsoft/onnxruntime |
| Whisper base code and weights | MIT | https://github.com/openai/whisper |
| Kokoro-82M v1.0 weights | Apache-2.0 | https://huggingface.co/hexgrad/Kokoro-82M |
| sherpa model conversions and English pronunciation lexicon | Upstream model package license | https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models |

The installed package retains the upstream Kokoro LICENSE. The engine, model,
and ONNX Runtime license texts beside this notice are also copied into the
installed Voice folder. All upstream binaries and model archives are pinned
and verified before extraction. The source and model links describe the exact
components, rather than suggesting the host application's license applies to
them. No eSpeak executable or legacy eSpeak data is installed.

This directory documents the native Voice package maintained in this repository.
It is not an instruction-only plugin or a third-party WebAssembly permission grant.
