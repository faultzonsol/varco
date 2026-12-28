# Measure Varco on Linux

Run from the root of the repository with Python 3.10 or later. These tests use the ordinary browser binary,
a separate X server at 1920 × 1080 and Mesa software rendering. Each sample starts a new process group with a
fresh temporary Varco profile. All pages are local. The runner sends keys only to the test window.

```sh
# In addition to the browser's build and runtime dependencies on Ubuntu 24.04
sudo apt install python3 xvfb xauth xdotool mesa-vulkan-drivers libgl1-mesa-dri
cargo build --locked --release -p varco-browser
perf/run target/release/varco --output target/baseline.json
```

To compare a change, keep a copy of the old executable before rebuilding. Run both on the same idle machine.
Use the same executable twice to see how much the results vary without a code change.

```sh
mkdir -p target/before
cp target/release/varco target/before/
# Make the change, then rebuild.
cargo build --locked --release -p varco-browser
perf/run target/before/varco target/release/varco --runs 9 --output target/comparison.json
perf/run target/before/varco target/release/varco --case layout --case canvas
```

Each case has one discarded warmup per executable and five measured runs by default. Change these with
`--warmups` and `--runs`. The order alternates AB, BA. The runner reads the executables to hash them before
starting, so even with zero warmups the startup test can have warm file caches.

## Read the results

| Case | What it measures |
| --- | --- |
| `startup` | Milliseconds from launching Varco with an empty tab until X11 reports a mapped Varco window. Includes polling overhead. The first page may still be blank. |
| `tabs` | MiB of anonymous resident memory (`RssAnon`) summed over the browser process group. Each of ten tabs must show its own title after laying out 200 entries. The runner waits one second after the last title. |
| `layout` | Milliseconds for 1,024 changes to a 256-row flex list, including text changes and synchronous checks of row width and list height. |
| `canvas` | Milliseconds for 800 batches of 240 circles, including reading and checking pixels each time. This exercises Canvas 2D with readback. |

Lower values are better. Each column gives the median and median absolute deviation. The change is the
median of the paired percentages `100 × (B / A − 1)`. The bracketed range gives the smallest and largest
observed changes. It has no statistical confidence level. Repeat small improvements before drawing conclusions.
The JSON includes raw samples, machine details and hashes of the binaries, runner and test pages.

The sandbox can prevent reading a page's `smaps_rollup`. A PSS total appears only for samples with every
process readable. A PSS comparison requires complete data across all measured runs. Anonymous memory excludes
file-backed and shared-memory mappings. Keep it separate from PSS and graphics memory.

The two page tests warm up inside each page before timing. A failed geometry or pixel check, timeout or browser
exit during a test fails the run. These targeted workloads leave full Speedometer, MotionMark and hardware
frame pacing to separate measurements.

## Canvas frames on a graphics card

The optional `canvas_frames` case draws 2,560 circles per frame plus strokes and a translucent rectangle.
It times 90 animation frames after 30 warmup frames. It checks pixels, canvas copies, incremental drawing,
clipping and resizing after the timer stops. The result includes frame pacing and is sensitive to the refresh
rate. The default cases and CI continue to use software rendering.

```sh
perf/run --gpu target/before/varco target/release/varco --case canvas_frames --runs 3
perf/run --gpu --threads target/release/varco canvas_frames
VARCO_CANVAS=cpu perf/run --gpu --threads target/release/varco canvas_frames
```

`--gpu` allows the system Vulkan drivers under Xvfb. OpenGL still uses llvmpipe. A software Vulkan device
or unavailable card leads to a CPU draw. Timing alone cannot confirm hardware use. On Linux, compare the
browser's DRM engine counters in `/proc/PID/fdinfo` during the two thread runs on drivers that expose them.
The window itself can also use Vulkan. Open the page with `#read` to exercise `willReadFrequently`.

By default Varco tries Vello for 256 to 8,192 solid shapes in a row after an unclipped full clear, up to
65,536 path elements and dash entries. The canvas must fit within 4,096 pixels on each side and 4,096 × 2,160
pixels in area. The CPU draws while the renderer starts. The renderer releases its buffers after ten seconds
without another eligible frame. `VARCO_CANVAS=cpu` disables the GPU path while keeping the IPC changes.

## Find where time goes

```sh
perf/run --threads target/release/varco layout
perf/run --threads target/release/varco canvas
```

The page pauses after warmup. The runner reads CPU time from Linux `schedstat` for each thread, sends Return
and reads the counters again when the result arrives. Times include input and result delivery. Threads that
end before the last snapshot are absent. Threads can run in parallel, so their times can add up to more than
the elapsed time. The thread name alone cannot distinguish JavaScript, DOM and layout work on the same thread.

For function names and source lines on a machine that allows Linux perf sampling, build with
`cargo build --locked --profile profiling -p varco-browser`. The executable is in `target/profiling/varco`.
On a desktop, record one local page and close the test window when its title shows the result.

```sh
profile_dir=$(mktemp -d)
VARCO_PROFILE="$profile_dir" perf record -o target/layout.data -e cpu-clock:u --call-graph dwarf -- \
    target/profiling/varco perf/pages/layout.html
perf report -i target/layout.data
```

This recording includes startup and warmup. Inspect the page and browser threads separately.
Use the release build for comparisons.

## Automation

Run `python3 -m unittest discover -s perf` to test the runner without a browser. In GitHub Actions, start
[performance](../.github/workflows/performance.yml) with the two run IDs of the [browser](../.github/workflows/browser.yml)
workflow while their Linux artifacts are available. It runs nine pairs per case and saves the summary and JSON
in the performance artifact. Compare results within a run because GitHub assigns different machines across runs.
