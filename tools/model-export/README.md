# Model export

Some commercially usable models have no published ONNX file. These scripts export them from the
upstream weights; `sigmaray models import <id> <file.onnx>` then installs the result and records its
SHA-256.

| Model id | Script | Upstream licence | Requirements |
|---|---|---|---|
| `realesrgan-x4plus` | `export_realesrgan.py` | BSD-3-Clause | `torch`, `onnx` |
| `moge-2-vits-normal` | `export_moge.py` | MIT (code and weights) | `torch`, `onnx`, `git+https://github.com/microsoft/MoGe.git` |

```sh
python -m venv .venv && . .venv/bin/activate      # Windows: .venv\Scripts\activate
pip install torch onnx "git+https://github.com/microsoft/MoGe.git"
python tools/model-export/export_realesrgan.py --out realesrgan-x4plus.onnx
python tools/model-export/export_moge.py --out moge-2-vits-normal.onnx
sigmaray models import realesrgan-x4plus realesrgan-x4plus.onnx
sigmaray models import moge-2-vits-normal moge-2-vits-normal.onnx
sigmaray models verify
```

Exports are not byte-identical across PyTorch versions. Reference hashes (PyTorch 2.14.1, opset 17):

| File | SHA-256 |
|---|---|
| `realesrgan-x4plus.onnx` | `38062f0b15f1e2dcd96054a75b87646c8c02a53ff3e63a418cd3cc4449f09977` |
| `moge-2-vits-normal.onnx` | `68932d7bb3bbdb04be3813eed8516feb2a23cf9e2653d7578fe126152a97eebc` |
