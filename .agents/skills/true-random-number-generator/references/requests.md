# Request examples

Supply a JSON object in a file or on standard input to `draw`. Use the same object with `check` for a basic column or `plan` for a table. To check a request without activating a device, run a command like this one.

~~~sh
printf '%s\n' '{"kind":"gamma","count":30,"args":{"shape":"2","scale":"1"}}' | python3 "$TRNG" plan
~~~

## A basic column

~~~json
{"distribution":"normal","count":200,"decimals":3,"mean":"50","sd":"8","source":"local"}
~~~

`uniform` uses inclusive `lower` and `upper`, or `mean` with a positive `radius`. For other laws, `radius` limits each value's distance from the nominal mean. `exponential` and `poisson` take a mean. `binomial` uses integer `trials` and string `probability`. Set `decimals` to zero for integer counts. Omit `tolerance` for a naturally fluctuating average. A tolerance of `"0.05"` bounds absolute sample-mean error. `"0"` fixes that average exactly if feasible. Both condition the joint sample.

## Random means

~~~json
{"kind":"random_mean","count":25,"decimals":3,"args":{"groups":"6","scope":"group","mean_law":"uniform","mean_low":"40","mean_high":"60","mean_decimals":"2","response":"normal","sd":"5"}}
~~~

This yields 150 observations. A fixed population mean is compatible with independent sampling. With `scope=group`, observations share a randomly drawn mean within each group. With `scope=row`, each observation gets a fresh mean and the marginal distribution is a mixture. Omit group tolerance in row mode. Repeated means are valid. A mean parameter describes the law before decimal rounding and range limits. These can shift the expected output. Bounded normal means are rounded and restricted to the specified grid. A discrete response requires zero output decimals. Bernoulli means must lie strictly between zero and one.

## Research tables

All `args` values are strings, including numbers, choices and booleans. Use numeric top-level `count` and `decimals`. Omit inactive arguments. For a supported processor, add `"source":"rdseed"` at the top level. `"timing":false` disables supplemental timings.

~~~json
{"kind":"blocked","count":48,"args":{"labels":"Control,Treatment","ratio":"1,1","blocks":"4,6"}}
~~~

A full block meets the allocation ratio. The last partial block in each stratum keeps its random prefix. Use `allocation` with `"balance":"true"` if exact totals across one list are required. Use opaque IDs, one per line. Match `strata` to the ID order.

~~~json
{"kind":"mv_normal","count":300,"decimals":4,"args":{"means":"0,2","sds":"1,1.5","correlation":"1,0.6\n0.6,1"}}
~~~

Use a symmetric positive definite input correlation matrix. Rounding and sample variation affect empirical correlations. `dirichlet` preserves an exact row sum of one, and `multinomial` preserves each trial total.

Use `catalog` to look up other fields, defaults, units and count interpretations. Inspect the resolved output dimensions with `plan` before drawing. `count` can mean observations per group, draws per repeat, items per stratum, replicates or rows.
