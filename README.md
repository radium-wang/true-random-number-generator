# True Random Number Generator

Generate research samples and random assignments from fresh hardware input. A Rust engine serves a native macOS app, a command-line tool and a [Codex Skill](.agents/skills/true-random-number-generator/SKILL.md). The default source takes differences from the Mac's built-in camera and microphone. You can generate a batch with the network disconnected.

## Why I built this

I started thinking about randomness after watching [Geng Tongxue (耿同学讲故事)](https://space.bilibili.com/1732848825) examine suspicious patterns in the data behind published papers. His videos made me curious about how people use pseudorandom number generators and what we can learn from the numbers they produce. I kept coming back to one question. **Could I build a true random number generator with the computer already on my desk?**

Try pointing a camera at a still scene or listening to a quiet room through a microphone. Two frames rarely match pixel for pixel, and even in silence the microphone readings fluctuate. I wanted to find out how much of that variation comes from unpredictable physical noise, how much comes from the device processing the signal, and what happens when the two sources are combined. That was the starting point for this project.

If you share that curiosity, I'd love your help testing it. Try it on your own hardware. Tell me where it works, where it fails, and what evidence would change your mind about the randomness of the output. A useful report can be as simple as the device class, software version, settings and a surprising result. Please leave out recordings, images, serial numbers and private study data.

## Scientific scope
Pseudorandom generators are useful for reproducible simulations. Misrepresenting simulated data as experimental observations is a separate issue, whatever the source of randomness. Label simulated observations as such.

This engine consumes new input as needed. It has no sampling seed, software stream generator or automatic fallback. A physical origin does not guarantee a specified entropy rate. The generator has no entropy-source certification. Use it for simulation, sampling and research randomization with an appropriate study protocol. Keep the original JSON for reproducibility. Repeating the request makes a new draw.

## Start without the app

Use Python 3.9+ and Rust 1.90+ with Cargo. For sensor access use macOS 14+ and Xcode command line tools with a current Swift SDK. On a compatible x86-64 computer, the CLI can use the RDSEED processor instruction on Linux, Windows or macOS. On Windows use the Python launcher or run `trng.exe` from a Rust build.

From the repository root, run the following commands in a POSIX shell. The first invocation builds the local-only engine. Cargo may fetch locked dependencies during setup. Set `CARGO_NET_OFFLINE=true` to use a populated cache. A portable package with a matching prebuilt CLI skips compilation.

~~~sh
TRNG=.agents/skills/true-random-number-generator/scripts/trng.py
python3 "$TRNG" sources
python3 "$TRNG" default
printf '%s\n' '{"distribution":"normal","mean":"50","sd":"8","count":100,"decimals":3}' |
  python3 "$TRNG" check
~~~

`sources`, `check`, `catalog`, `plan`, `verify` and `export` do not start capture. The following example opens both built-in sensors. Grant access if macOS prompts. Choose a new directory for each draw.

~~~sh
printf '%s\n' '{"distribution":"normal","mean":"50","sd":"8","count":100,"decimals":3}' |
  python3 "$TRNG" draw run-01
python3 "$TRNG" verify run-01/batch.json
~~~

The wrapper saves `batch.json` and exports those same values to `values.csv`. To use compatible processor hardware, set `"source":"rdseed"` in the request. Check `rdseed_advertised` first. A virtual machine can emulate the instruction. A positive feature flag alone cannot authenticate the hardware.

On Windows, use `py -3 .agents\skills\true-random-number-generator\scripts\trng.py sources` from the repository. If the processor advertises RDSEED and you trust the hardware, put `{"source":"rdseed","distribution":"uniform","count":100,"decimals":4}` in `request.json`. Replace `sources` with `draw run-01 request.json` in the command above.

## Desktop app

~~~sh
bash Scripts/build-macos.sh
open "dist/True Random Number Generator.app"
~~~

The app follows the system language by default. Use the globe in the upper right or the **Language** menu to switch between English and Simplified Chinese. Your choice persists across launches. Switching languages preserves the current draw. JSON keys, column identifiers and exported data stay the same. System permission dialogs follow macOS language settings.

The build script compiles the Rust engine and two Swift executables, includes the permission descriptions, signs the bundle locally and verifies it. This is an ad hoc build without Apple notarization. To keep an existing app, pass a different output directory. To build one app for Apple silicon and Intel, first install both Rust targets with `rustup target add aarch64-apple-darwin x86_64-apple-darwin`, then run `bash Scripts/build-macos.sh --universal dist/universal`.

The program starts with a preview. Only **Generate** requests data. **Source & checks** shows the inputs for a completed batch. Export JSON to reopen with **Verify JSON**. CSV and plain text contain the observations only. Tables in plain text use tabs.

## Choose a task

| Workspace | Available operations |
| --- | --- |
| Basic samples | Uniform, normal, Poisson, exponential and binomial. Set count, precision, optional per-value bounds and optional batch mean tolerance. |
| Random means | Draw a uniform or bounded normal mean parameter for each group or each observation. Generate normal, uniform, exponential, Poisson or Bernoulli responses. |
| Distributions | Lognormal, gamma, beta, Weibull, chi-square, Student's t, F, triangular, Cauchy, Laplace, logistic, Gumbel, Pareto, Rayleigh, Bernoulli, geometric, negative binomial and hypergeometric. |
| Study design | Permutation, sampling with or without replacement, stratified sampling, bootstrap indices, weighted categories, allocation, stratified variable blocks, randomized factorial designs and Latin hypercubes. |
| Multivariate | Correlated normal vectors, Dirichlet compositions, multinomial counts and independent matrices. |

Use `catalog` for task-specific fields, defaults and count semantics. Use `plan` to resolve dimensions without sampling. The [request examples](.agents/skills/true-random-number-generator/references/requests.md) include structured allocation and multivariate requests. For instance, the following draws four mean parameters and 30 observations per group.

~~~sh
printf '%s\n' '{"kind":"random_mean","count":30,"decimals":3,"args":{"groups":"4","scope":"group","mean_low":"40","mean_high":"60","mean_decimals":"2","response":"normal","sd":"5"}}' |
  python3 "$TRNG" draw groups-01
~~~

- Basic requests use `distribution`. Study requests use `kind`. Supply `count` and `decimals` as integers, `timing` as a boolean, basic decimal parameters as strings, and all study `args` values as strings. Use up to 100,000 rows and 0–9 output decimals. Task-specific limits also apply.
- `radius` limits each basic value's distance from the nominal center. Uniform samples use an inclusive decimal grid. Continuous normal and exponential values are rounded onto the grid and then restricted to allowed grid values. A coarse grid or a narrow interval can shift the expected value. All numerical laws have finite precision and finite reachable tails.
- Omit `tolerance` for natural sample mean variation. With `"tolerance":"0.05"` the absolute sample-mean error is at most 0.05. Zero requests an exact mean. The engine conditions the entire batch and rejects infeasible settings. These restrictions can induce dependence. A fixed population parameter by itself is compatible with independent draws.
- In `random_mean`, `scope=group` shares a latent parameter within a group. `scope=row` draws one per observation, producing a mixture without a shared group target. Centers can repeat. The table keeps the parameter, observation and observed group mean separate.
- Use coded IDs. In a blocked design each complete block satisfies its ratio. A short final block is a random prefix. Select balanced allocation when exact overall totals are required. Protect allocation lists and avoid previewing future assignments in a blinded study.

## Physical sources and limits

| `source` | Input and trust assumptions |
| --- | --- |
| `local` | Built-in camera and microphone. Both must work. This is the default. |
| `camera` / `microphone` | One built-in Mac device. Microphone-only operation takes about 11 seconds per 2,048 usable bytes at 48 kHz and is capped at 32 KiB per batch. |
| `rdseed` | Fresh successful [RDSEED](https://www.intel.com/content/www/us/en/developer/articles/guide/intel-digital-random-number-generator-drng-software-implementation-guide.html) words from a supported x86-64 CPU. The processor and execution environment must be trusted. |
| `quantum` | Optional HTTPS request to [LfD](https://www.lfdr.de/QRNG/). Its hardware claim depends on the operator. The operator can observe the requested length, timing and returned bytes. |
| `hybrid` | Both Mac sensors plus a length-matched external stream, combined by XOR. Both sides are checked separately and both must succeed. |

The last two modes require a build with the `remote` feature, enabled in the desktop build. The Skill's executable excludes the network client. No mode sends recordings, images, IDs, requested distributions or sampled observations to a service.

The Mac helper discards startup samples, then measures green-channel differences between nonoverlapping frame pairs and differences between nonoverlapping pairs of PCM samples. Only differences go through the local pipe. The engine checks them before conditioning. Each 256-bit SHA-256 result consumes a disjoint block of 4,096 camera differences, supplemented by audio in dual mode, or 4,096 audio differences in microphone-only mode. This compression ratio is an engineering choice. It does not establish 256 bits of entropy.

By default, timing variation from CPU work, memory access and cached reads of the executable supplements the main input. These timings may be correlated and carry no independent entropy credit. Set `"timing":false` to omit them. Hardware errors, unstable sources, replay alerts and budget exhaustion stop the draw. There is no silent substitution.

A per-user ledger stores block fingerprints. Mac data lives under `~/Library/Application Support/TrueRandomNumberGenerator`, Linux uses the XDG state directory and Windows uses local app data. `TRNG_STATE_DIR` overrides the location. Keep the ledger between runs to retain replay history. The tool processes media in memory and never saves a recording or a frame.

## Verify and reuse

A batch JSON records settings, values, input counts, health summaries, an input commitment and a SHA-256 checksum. Verification recomputes the record, including distribution or design constraints. This detects accidental changes. Anyone with the file can compute a new checksum, so it cannot authenticate an author, a device or an experiment. Keep audit records in a trusted location. The basic distribution check is advisory and never causes a redraw.

Source assessment and output statistics answer different questions. See [NIST SP 800-90B](https://csrc.nist.gov/pubs/sp/800/90/b/final) for entropy-source assessment, [RFC 4086](https://www.rfc-editor.org/rfc/rfc4086.html#section-3.2.1) for physical input considerations, and [NIST's guidance on statistical tests](https://csrc.nist.gov/News/2022/decision-to-revise-nist-sp-800-22-rev-1a) for limits on interpreting test results.

## Codex and direct CLI use

Open this repository in Codex and invoke `$true-random-number-generator`. For example, ask it to plan four groups of 30 normal observations with a fresh mean for each group, then generate and verify one local batch.

To share the Skill independently, run `python3 Scripts/package-skill.py portable.zip`. Add `--with-host` to include a local-only executable for the build machine's platform. Extract the whole `true-random-number-generator` directory into a project's `.agents/skills/` directory. Keep `assets/engine` alongside the script.

For the Rust CLI alone, build with `cargo build --locked --release --no-default-features`. It supports RDSEED where available. Use the Skill build or the app build to include the Mac sensor helper. Run `trng help` to list commands. `generate` and `study` return new JSON. `csv` and `table` draw new samples. `export` converts an existing verified JSON batch. `bytes N` sends binary output to a pipe or file and the receipt to standard error. Run `cargo test --locked` for the implementation tests without opening any devices.
