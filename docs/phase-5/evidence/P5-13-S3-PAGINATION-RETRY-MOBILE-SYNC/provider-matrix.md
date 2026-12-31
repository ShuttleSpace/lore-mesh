# S3 Provider Matrix (P5-13)

This matrix documents the implemented alias and protocol behavior plus what was actually
verified. It is not a claim that real cloud accounts were exercised.

| Provider | Accepted aliases | Endpoint / path-style defaults | Clock-skew / retry handling | Verification |
| --- | --- | --- | --- | --- |
| AWS S3 | `aws`, `s3` | Default endpoint `s3.{region}.amazonaws.com`; virtual-hosted by default; explicit `endpoint` + `path_style` supported | `RequestTimeTooSkewed`, `x-amz-date`/`Date`, transient 5xx/408, `Retry-After`/`x-amz-retry-after`, throttling codes, ambiguous write guard | Protocol-format unit tests; no real AWS credentials |
| Cloudflare R2 | `r2`, `cloudflare`, `cloudflarer2`, `cloudflare-r2`, `cloudflare_r2`, `cf-r2` | Requires explicit `endpoint` (e.g. `https://<account>.r2.cloudflarestorage.com`); path-style default true | Same policy; `SignatureDoesNotMatch`/time-skew wording variants recognized; throttling codes supported | Protocol-format unit tests; no real R2 credentials |
| Alibaba OSS | `oss`, `aliyun` | Default endpoint `{region}.aliyuncs.com`; virtual-hosted by default | `RequestTimeTooSkewed` with RFC3339 `<ServerTime>` body; throttling codes and `Retry-After` supported | Unit test with OSS-style skew body; no real OSS credentials |
| Tencent COS | `cos`, `tencent` | Default endpoint `cos.{region}.myqcloud.com`; virtual-hosted by default | `RequestTimeTooSkewed` / `SignatureDoesNotMatch` with time-skew message + `Date` header; throttling codes supported | Unit test with COS-style skew response; no real COS credentials |
| CloudNext | `cloudnext` (S3-compatible) | Requires explicit endpoint; path-style default true | Same S3-compatible policy | Alias parser unit test + synthetic/fake S3 tests; no CloudNext credentials |
| RustFS (local) | `rustfs`, `compatible`, `s3-compatible`, `custom` | `http://127.0.0.1:19000`, bucket `lore-mesh-test`, path-style true | Same policy; live pagination and fake-server retry tests | Live RustFS 1,005-object pagination; unit/integration tests |
| Other S3-compatible | `compatible`, `s3-compatible`, `custom`, `rustfs` | Explicit endpoint/path-style recommended | Same policy | Fake S3/transport unit tests |

## Verified behaviors common to all providers

- `ListObjectsV2` uses `list-type=2`, `max-keys=1000`, `prefix` and `continuation-token`; truncated
  pages must include a fresh token, and cycles/repeats fail closed.
- Retry defaults: 4 attempts including the initial request, 200 ms base delay, 5 s maximum delay,
  exponential backoff with 50–100% jitter.
- GET/HEAD retry transport failures and transient statuses; throttled requests retry; ambiguous
  PUT/POST 5xx failures are returned for reconciliation rather than blindly repeated.
- `Retry-After` and `x-amz-retry-after` are honored as integer seconds or HTTP dates and clamped to
  the policy maximum.
- Clock correction is applied at most once per request, only within ±7 days, and uses
  `x-amz-date`, `Date`, or RFC3339 `<ServerTime>` when present.

## Not verified

- Real provider TLS endpoints, CORS configuration, IAM policy errors, provider-specific throttling
  limits, large-list pagination over 1,000 objects against real cloud backends, and live clock
  skew against AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS or CloudNext.
- To validate: supply temporary least-privilege test buckets and run
  `live_list_objects_v2_paginates_beyond_one_thousand_objects` plus the retry/skew paths against
  each provider, then revoke credentials.
