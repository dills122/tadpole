# Local patches to nfsserve 0.11.0

Upstream: https://github.com/huggingface/nfsserve (BSD-3-Clause, see LICENSE). Vendored from the
crates.io 0.11.0 source for Treepool V.1 (`vfs/`). Nothing else in the crate is changed.

1. `src/transaction_tracker.rs`: `is_retransmission` ran `housekeeping` (a `HashMap::retain` over
   every transaction of the last 60 s) on **every request**, under one lock shared by all
   connections. Per-request cost therefore grew with the request rate. The sweep now runs at most
   once per second. Added unit tests. Expired entries live up to one second longer.

Upstream should get the same fix. Not filed from here.
