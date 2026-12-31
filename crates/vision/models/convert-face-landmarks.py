"""Stores the weights of a converted model as 16-bit floats again (SOURCE.md): convert-face-landmarks.py IN OUT.

tf2onnx widens them to 32 bits, which doubles the file. Refuses to lose anything: a tensor that does not
survive the way through 16 bits stays as it is, and is reported."""

import sys

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

model = onnx.load(sys.argv[1])
graph = model.graph
weights, casts, kept = [], [], 0
for tensor in graph.initializer:
    values = numpy_helper.to_array(tensor)
    if values.dtype == np.float32 and values.size > 16:
        half = values.astype(np.float16)
        if (half.astype(np.float32) == values).all():
            name = tensor.name + "_f16"
            weights.append(numpy_helper.from_array(half, name))
            casts.append(helper.make_node("Cast", [name], [tensor.name], to=TensorProto.FLOAT))
            continue
        kept += 1
    weights.append(tensor)
nodes = casts + list(graph.node)
del graph.initializer[:], graph.node[:]
graph.initializer.extend(weights)
graph.node.extend(nodes)
onnx.checker.check_model(model)
onnx.save(model, sys.argv[2])
print(f"{len(casts)} tensors as f16, {kept} kept as f32")
