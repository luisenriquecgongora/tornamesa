# Spleeter, 4 stems

The files `vocals.onnx`, `drums.onnx`, `bass.onnx` and `other.onnx` in this folder are Deezer's
Spleeter 4-stem model. They are not in the repository: run `python scripts/fetch_models.py`.

- **Weights:** Copyright (c) 2019-present, Deezer SA. MIT licence, see `LICENSE`. The authors' paper says
  "source code and pre-trained models are available on github and distributed under a MIT license"
  (Hennequin et al., JOSS 5(50), 2154, 2020, https://doi.org/10.21105/joss.02154).
- **ONNX files:** exported by https://huggingface.co/Best-Practice/spleeter-4stems-onnx (Apache-2.0,
  https://www.apache.org/licenses/LICENSE-2.0), from the U-Net of sherpa-onnx (Apache-2.0), changed there to use
  ELU activations. Unmodified here except for their file names.
- **Checked:** every weight of the 32-bit export is identical to the one in Deezer's own `4stems.tar.gz`
  (sha256 `3adb4a50...`); the 16-bit files used here are those numbers rounded.
