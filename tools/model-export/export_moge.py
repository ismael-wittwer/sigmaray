"""Export MoGe-2 ViT-S (MIT code and weights) to ONNX for `sigmaray models import moge-2-vits-normal`.

    pip install torch onnx "git+https://github.com/microsoft/MoGe.git"
    python tools/model-export/export_moge.py --out moge-2-vits-normal.onnx
    sigmaray models import moge-2-vits-normal moge-2-vits-normal.onnx

Input `image` [1, 3, S, S] RGB in 0..1 (ImageNet normalisation happens inside the model).
Outputs, in order: `depth` [1, S, S] (camera distance, larger = farther), `normal` [1, 3, S, S]
(camera space, unit length) and `mask` [1, S, S] (valid-geometry probability).

MoGe derives its token grid from the aspect ratio in Python, so the graph is exported for one
square size; Sigmaray resizes to it (`size` in the catalog pipeline).
"""

import argparse
import hashlib
import pathlib

import torch
from torch import nn


class Export(nn.Module):
    def __init__(self, model, num_tokens):
        super().__init__()
        self.model = model
        self.num_tokens = num_tokens

    def forward(self, image):
        out = self.model(image, self.num_tokens)
        depth = out["points"][..., 2]
        normal = out["normal"].permute(0, 3, 1, 2)
        return depth, normal, out["mask"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", default="Ruicheng/moge-2-vits-normal", help="Hugging Face model id")
    ap.add_argument("--size", type=int, default=518, help="square input size (multiple of 14)")
    ap.add_argument("--out", default="moge-2-vits-normal.onnx")
    ap.add_argument("--opset", type=int, default=17)
    args = ap.parse_args()
    if args.size % 14:
        raise SystemExit("--size must be a multiple of 14")

    from moge.model.v2 import MoGeModel

    model = MoGeModel.from_pretrained(args.repo).eval()
    model.onnx_compatible_mode = True
    tokens = (args.size // 14) ** 2
    net = Export(model, tokens).eval()

    dummy = torch.rand(1, 3, args.size, args.size)
    with torch.no_grad():
        torch.onnx.export(
            net,
            dummy,
            args.out,
            input_names=["image"],
            output_names=["depth", "normal", "mask"],
            opset_version=args.opset,
            dynamo=False,
        )
    digest = hashlib.sha256(pathlib.Path(args.out).read_bytes()).hexdigest()
    print(f"wrote {args.out}\nsha256 {digest}")


if __name__ == "__main__":
    main()
