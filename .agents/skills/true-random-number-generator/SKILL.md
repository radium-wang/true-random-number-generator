---
name: true-random-number-generator
description: Generate fresh physical-source random numbers and research randomizations on the user's own hardware with the local Rust sampler. Use for sensor noise, RDSEED, distributions, random means, study allocation, or verification of this project's batches. For a reproducible software seed or a general statistics question, use another workflow.
---

# True Random Number Generator

The script works from this repository or a complete portable skill package. The GUI can stay closed. Respond in the user's language. Keep JSON keys, CSV headers, identifiers and data unchanged.

1. Set `TRNG` to the absolute path of `scripts/trng.py` relative to this file. Run `python3 "$TRNG" sources`. On Windows use the Python launcher and equivalent paths. This checks the build without opening devices. The script uses an included binary when it matches the source, otherwise it builds with Rust 1.90+ and, on macOS, Xcode command line tools. Cargo may download locked dependencies during the first build. Set `CARGO_NET_OFFLINE=true` for an air-gapped build with cached dependencies.
2. Honor the requested physical source and permission scope. For Mac built-ins, use `local` for both camera and microphone, `camera` or `microphone` for one device. The helper indicator only establishes that the helper exists. For a compatible x86-64 processor, explicitly set `"source":"rdseed"` when `rdseed_advertised` is true. A virtual machine may emulate this instruction. If a source fails, report the failure. Never substitute software-generated values, aged data, another device or a network service.
3. Plan without capturing. Use `default` and `check` for one column. For tables, run `catalog`, choose the entry by `kind` and run `plan`. Read [request examples](references/requests.md) for random means, allocation, multivariate sampling and conditional constraints. Keep the sample size, precision, dependence and design explicit.
4. For a new batch run `python3 "$TRNG" draw NEW_DIRECTORY request.json` once. The directory must not exist. The script checks the request, samples, verifies the saved JSON and derives CSV from those exact rows. Skip this step for previews or existing batches.
5. Use `verify batch.json` to check an existing result. Use `python3 "$TRNG" export batch.json > new-values.csv` with a new filename to convert it without fresh sampling. Report the selected source, actual row count, distribution or design, dependence and output paths. Preserve any warnings and the original batch. Do not redraw in search of attractive values or a passing statistic.

Distinguish simulated values from measured observations. A checksum checks internal consistency. It cannot establish physical origin, entropy, authorship or authenticity. Keep raw media and device identifiers out of logs. Do not upload private requests, participant identifiers or sample files.
