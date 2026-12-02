# Async and cancellation

**Section 3.2**: Non-blocking slow math, cancellation, stale result overwrites, wrong result handling.

- Math operations can run in background without blocking UI
- Cancel mechanism allows aborting long-running computations  
- Stale results are correctly overwritten by newer input
- Wrong results flagged with clear error indicators

This document tracks the async/cancel behavior in the mathcraft brief.

