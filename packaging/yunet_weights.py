"""Reproduce the face detector asset from the pinned MIT YuNet ONNX graph.

Run with Python, numpy and onnx installed, passing the local ONNX path.
Only the weights are needed at runtime. No Python or ONNX installation ships.
"""
import argparse
import hashlib
from pathlib import Path

import numpy as np
import onnx

REV = "48b10fa505aeb51fbd127fc60a5c660040e823b7"
MODEL = f"https://media.githubusercontent.com/media/opencv/opencv_zoo/{REV}/models/face_detection_yunet/face_detection_yunet_2023mar.onnx"
SHA256 = "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4"


def pack(model):
    if hashlib.sha256(model).hexdigest() != SHA256:
        raise ValueError(f"Expected {MODEL} with SHA256 {SHA256}")
    graph = onnx.load_from_string(model).graph
    params = {p.name: onnx.numpy_helper.to_array(p) for p in graph.initializer}
    output = bytearray()

    def conv(index):
        node = graph.node[index]
        if node.op_type != "Conv":
            raise ValueError("Unexpected graph")
        kernel, bias = (params[name] for name in node.input[1:])
        if index == 0:
            # Convert BGR input to RGB by permuting the input channels.
            kernel = kernel[:, ::-1, :, :]
        # Place output channels adjacent so Rust can vectorize across them.
        for value in (bias, np.transpose(kernel, (2, 3, 1, 0))):
            output.extend(value.astype("<f4", copy=False).tobytes())

    # Stem, feature extractor and pyramid in topological order.
    for i, op in enumerate(graph.node[:52]):
        if op.op_type == "Conv":
            conv(i)
    # Group class, objectness and box heads by stride. Omit unused landmarks.
    for level in range(3):
        for head in (52, 64, 58):
            conv(head + level * 2)
            conv(head + level * 2 + 1)
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, epilog=MODEL)
    parser.add_argument("onnx", type=Path)
    args = parser.parse_args()
    target = Path(__file__).resolve().parents[1] / "assets/yunet/face.f32"
    target.write_bytes(pack(args.onnx.read_bytes()))
