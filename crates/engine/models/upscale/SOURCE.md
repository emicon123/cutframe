# Upscaling model

`2xNomosUni_compact_multijpg_ldl.f16.bin` is 2xNomosUni_compact_multijpg_ldl by Philip Hofmann, **converted to 16-bit
floats** and to Cutframe's own small format (ADR-0019, `src/upscale/model.rs`). It is embedded into the app with
`include_bytes!`; a test checks its SHA-256.

| | |
|---|---|
| Upstream | https://huggingface.co/Phips/2xNomosUni_compact_multijpg_ldl |
| File | `2xNomosUni_compact_multijpg_ldl.safetensors` |
| Commit | `65a50da3ae0ca7dc89cbea49d913b510405483ee` |
| Upstream size and SHA-256 | 2 406 816 bytes, `dec25af2672783ce2214c38d6a70caf8c3d8a640d6f4d87b543b264cafd74110` |
| Converted size and SHA-256 | 1 201 320 bytes, `82d6464a22cf93eaa605701fea94d2407c17a48157e0f5773faed21f8322ce09` |
| Licence | CC BY 4.0, as its model card says; notice in `LICENSE.txt` |
| Author | Philip Hofmann |

The model card names `2x-Compact-Pretrain` as the model it was trained from; https://openmodeldb.info/models/2x-Compact-Pretrain
lists that one (by Zarxrax) under the WTFPL. The card names no licence for the training pictures (ADR-0019, Consequences).

To convert the file again, from the repository's root:

```bash
CUTFRAME_UPSCALE_SOURCE=<the safetensors file> CUTFRAME_UPSCALE_TARGET=<the new file> \
  cargo test -p engine --lib convert_the_model_file -- --ignored
```
