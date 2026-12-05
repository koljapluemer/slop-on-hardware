# brainbench

Software-rendered spinning brain (theadoc brain-atlas look), to measure what the MT6752 can do.

```sh
uv run scripts/pack-atlas.py ~/GITHUB/theadoc/theadoc/src/datasets/brain-atlas/files work/brain-0.3.bin --shell 0.3
cd brainbench
cargo run --release -- ../work/brain-0.3.bin --ppm /tmp/x.ppm --angle 30      # host: one frame
RUSTFLAGS="-C target-cpu=cortex-a53" cargo build --release --target armv7-unknown-linux-musleabihf \
  --config 'target.armv7-unknown-linux-musleabihf.linker="rust-lld"'
adb push target/armv7-unknown-linux-musleabihf/release/brainbench ../work/brain-0.3.bin /data/local/tmp/
adb shell 'cd /data/local/tmp && ./brainbench brain-0.3.bin --bench 100 [--threads 8] [--fb] [--target putamen]'
```
Results: `../NOTES.md` ("3D brain feasibility").
