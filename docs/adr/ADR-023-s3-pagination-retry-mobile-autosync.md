# ADR-023: S3 Pagination/Retry Hardening and Mobile Auto-Sync

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / pending independent review
- Related requirements / tasks: P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC, ADR-016, ADR-021

## Context

ADR-021 introduced basic `ListObjectsV2` continuation-token handling, a single clock-skew retry
and one GET/HEAD transport retry. Real S3-compatible providers differ in error codes, error bodies
and throttling headers, and a repository bucket can easily exceed 1,000 objects. In parallel,
Android, iOS and OHOS had object-store CLI paths but no user-facing auto-sync flow or native
background scheduling.

## Decision

1. **Pagination fails closed on malformed pages.** `ListObjectsV2` follows
   `NextContinuationToken` until `IsTruncated` is false. A truncated page without a token, an
   empty token, or any token already seen in the walk is an error rather than silent truncation
   or an infinite loop.
2. **Retries are bounded and classify safe vs. ambiguous writes.** `RetryPolicy` defaults to four
   attempts, 200 ms base delay, 5 s cap and exponential jitter. `Retry-After` and
   `x-amz-retry-after` are honored as seconds or HTTP dates. GET/HEAD retry on transport failures,
   408/5xx and throttling; throttled writes (`429`, `SlowDown`, etc.) may retry because the service
   rejected the request; ambiguous PUT/POST 5xx responses are never automatically retried.
3. **Clock skew is corrected once from provider-specific signals.** The client recognizes
   `RequestTimeTooSkewed` and provider message variants (`SignatureDoesNotMatch`,
   `InvalidArgument`, `AccessDenied` with time-skew wording), reads server time from `x-amz-date`,
   `Date`, or RFC3339 `ServerTime` in the error body, clamps correction to seven days, and retries
   the request once.
4. **Provider aliases are explicit data, not call-site conditionals.** AWS/S3, Cloudflare R2
   variants, Aliyun OSS, Tencent COS, and S3-compatible providers including CloudNext and RustFS
   map to the existing `Provider` variants; behavior differences stay in `Provider` methods.
5. **Mobile auto-sync is a native UI plus platform scheduler over the existing CLI.**
   Android uses `JobScheduler`/`JobService`; iOS uses a UIKit app with `BGAppRefreshTask`; OHOS
   uses a `WorkSchedulerExtensionAbility`. All three persist configuration/status locally, guard
   against concurrent runs, and expose repository path, auto-sync toggle, manual sync and status
   in the UI. Bundled CLIs are staged with executable permissions when HAP/app-bundle packaging
   strips them.

## Alternatives considered

- **Retry every failed write**: rejected because a 5xx or timeout may have succeeded; callers must
  reconcile before retrying.
- **Silent stop on a truncated page without token**: rejected because it causes incomplete latest
  discovery with no visible error.
- **Web-only background sync on mobile**: rejected because mobile OSes suspend WebViews and
  require native schedulers for reliable background execution.
- **Simulator-only background claims**: rejected; simulator capability limits are reported in UI
  and evidence rather than mocked as OS scheduling.

## Consequences

- Long object lists and provider quirks are handled without changing the object layout.
- Mobile users get a consistent auto-sync flow while repository format and CLI contracts stay
  unchanged.
- Real cloud providers, physical iOS/OHOS devices and signed OHOS app-sandbox execution remain
  external validation items.

## Verification

- `docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC/objectstore-tests.log`
- `docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC/rustfs-list-pagination-live.log`
- `docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC/android-autosync-*`
- `docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC/ios-autosync-*`
- `docs/phase-5/evidence/P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC/ohos-autosync-*`
