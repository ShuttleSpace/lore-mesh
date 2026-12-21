# P-1-04 Link Closure Report

Source kind: real_lore CLI public API.

lib dump fragment addresses: [{"path": "src/small.txt", "addr": "c6e9869f7879097cad938c88d92bc846bb0ca51b2ba30205c0c15127289731a8-01a2939a52c2772bb698cf8549c132cd"}, {"path": "src/data.bin", "addr": "68491e4b1801e11488d50922433ef2a109259515831aca9b5bf1cfd29df968ff-01a2939a52c2772bb698cf84714f5f0d"}]

fragment-query-local:
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"68491e4b1801e11488d50922433ef2a109259515831aca9b5bf1cfd29df968ff-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":true,"subfragment":false,"flags":1310721,"payloadSize":320,"contentSize":2097152}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"4fefdb81a88091072c9db620d95c925def0ea1aee1b999cb0e4c4a6885bf9cc0-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"d01ea9dfa02bdb26bc08ffceb32c6a58a38b3d8bfa9f906f29299d6bfdcddb7a-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"8d6aae26a9d3d69d0db7a246bd9f8cd24e454fa83be663430a0ca1b39b593aa3-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"f129e3c6d47bf00f5de3414dba2725a8c65292456dc77370ea42f71819be9c8a-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"79ada6cdcb289f6106bc9ec02a01c90f39e703d7793241051790cf2b6a304f49-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"8bc1cadbb4df12cdecae5ee0dd14ccac65c9310e471d972a4ade524ba345d6dd-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"7d26e16d654e913d90d183a81fea21f73466c13978af50f70f38208b5a8d63bc-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"repositoryStoreImmutableQuery","data":{"address":"4b42e381f2066731e70f5b179f5b2646316bb9fc35c3bd1c437a9b4a2308a9a9-01a2939a52c2772bb698cf84714f5f0d","remote":false,"status":0,"payload":false,"subfragment":true,"flags":262152,"payloadSize":285,"contentSize":262144}}
{"tagName":"complete","data":{"status":0,"error":{"errorCode":0,"message":"","traceLocations":[]}}}

fragment-verify-local exit=0
Fragment: 68491e4b1801e11488d50922433ef2a109259515831aca9b5bf1cfd29df968ff
Location: group 104, bucket 0
Index path: /private/tmp/lore-fragment-work/lib/.lore/immutable/index/68/index_00
Entries in bucket: 2
Packfile entries checked: 1

Matches (1):
  [0] slot=0 index=1
      repository: 01a2939a519d7139bea8579aab896b6f
      address: 68491e4b1801e11488d50922433ef2a109259515831aca9b5bf1cfd29df968ff:01a2939a52c2772bb698cf84714f5f0d
      flags: 0x140001
      payload: 320 bytes
      content: 2097152 bytes
      pack: file=1 offset=32
      last_access: 1797772694

Fragment status: OK

link-add exit=0
Cloning repository 01a2939a519d7139bea8579aab896b6f branch main into /private/tmp/lore-fragment-work/app
Cloned 2/0 files (2.00 MiB/0 bytes)
Cloned in 0.02s
Added link and staged for commit
Branch: e726318bbc3fd75ac8733a7e030cc35b
Revision: 2a52c5fc3de3b6f576b958102f70a618202e723441d60e3722f2404d7d2350f6
A vendor/lib/

app-commit2 exit=0
Fragmenting files and updating tree hashes
Committing staged changes
Stored history for 1 nodes
Repository: 01a2939a53287088a857ff7923ac650a
Revision  : 2
Signature : b6bec63ad7f96adec89a348603faf5de40b7b850027779569b3ba6daeb4831ac
Parent    : 96e0d18c0f3af2824975671f623bfd2ae068f6f0fac8fdd13d0336d0ab4ae468
Branch    : e726318bbc3fd75ac8733a7e030cc35b
Date      : Sun, 20 Dec 2026 13:18:14 +0000
    link lib
Commit succeeded

link_closure_fresh_clone_data_bin_roundtrip=True path=/tmp/lore-fragment-work/app-clone/vendor/lib/data.bin exists=True

link-update exit=0
Verifying 1 link changes with local file system
Updated link and staged for commit
Branch: e726318bbc3fd75ac8733a7e030cc35b
Revision: 4a7bc73f02375627c08dbe7d175486a2eb5836521f072bb6885bb2668380bc72
M vendor/lib/

app small after link update: lib-v2


duplicate_prefetch_idempotent=PASS
