# Lo C ABI bindings

`contracts/c/lo_public.h` is the single source of truth for the stable C ABI.
Generated artifacts must be derived from that header; hand-written wrappers live
outside this directory. Opaque handles are integer tokens validated by the Rust
FFI registry, so stale or repeated release never dereferences freed memory.

Build/test:

```sh
python3 tests/ffi/run_ffi_tests.py
```
