---
title: "Adaptive Indexing for Low-Latency Document Streams"
authors:
  - Elena Vance
  - Marcus Chen
  - Priya Subramanian
year: 2025
doi: "10.1234/folio.2025.0042"
keywords:
  - document indexing
  - streaming retrieval
  - inverted index
  - latency
pages: 2
fonts:
  - Times-Bold
  - Times-Italic
  - Times-Roman
lang: en
source: en-two-column.pdf
tags:
  - article
---

# Adaptive Indexing for Low-Latency Document Streams

Elena Vance, Marcus Chen, Priya Subramanian

*Department of Computer Science, Northbridge University, Seattle, WA, USA*

Published: March 2025 | DOI: 10.1234/folio.2025.0042

> [!abstract] Abstract
> Continuous document ingestion pipelines must serve keyword and phrase queries within milliseconds of publication while keeping memory overhead predictable. Traditional inverted indexes batch updates into immutable segments, forcing operators to trade query throughput against index freshness. We present *StreamTier*, an adaptive indexing architecture that combines a lock-free mutable front buffer with size-tiered background compaction. Across three synthetic news and scholarly workloads, StreamTier cuts 99th-percentile visibility latency by 62% while sustaining over 14,000 queries per second on commodity hardware.

**Keywords:** *document indexing, streaming retrieval, inverted index, latency*

## 1. Introduction

Modern digital libraries and collaborative knowledge bases ingest thousands of revised records every minute. Users expect newly published material to become searchable in *near-real-time* without degrading tail latency for analytical readers. This tension is known as the **freshness-latency trade-off**, and it remains a central design challenge in full-text search engines.

Log-structured merge (LSM) engines mitigate random disk writes by buffering incoming postings in memory and flushing sorted immutable runs. However, frequent flushes proliferate small segments, inflating query fan-out and cache misses. Conversely, aggressive background merges compete with foreground readers for I/O bandwidth and CPU cycles, causing periodic latency spikes during bursty arrivals.

In this paper we analyze how dynamic segment sizing and query-aware compaction pacing resolve this conflict *in situ*. Rather than relying on static flush intervals, our scheduler tracks active reader concurrency and posting-list skew to decide when to seal a mutable buffer and how aggressively to merge cold tiers.

## 2. System Architecture

StreamTier organizes an index partition into three cooperative stages that decouple ingestion from long-term storage layout:

- **Mutable Arena:** an append-only memory region accepting tokenized documents with wait-free readers.
- **Warm Tier:** compressed in-memory segments holding the most recent 15 minutes of updates.
- **Cold Tier:** memory-mapped disk segments compacted asynchronously under an I/O budget.

### 2.1 Tiered Segment Buffers

Incoming documents are parsed by stateless worker threads and appended to the active arena using atomic bump-pointer allocation. Each term points to a linked chunk list whose block size doubles from 16 to 256 posting entries. Readers capture an epoch snapshot before traversing a list, guaranteeing **snapshot isolation** without acquiring per-term locks.

Once an arena crosses its adaptive byte threshold, the coordinator seals it instantly and installs a fresh arena for subsequent writers. Sealing takes less than 80 microseconds because no postings are copied on the critical path; encoding into delta-compressed warm segments runs on dedicated background threads.

### 2.2 Background Compaction Policy

Merging segments strictly by size ignores query load. When read traffic peaks, even modest compaction throughput can evict hot dictionary blocks from the page cache. StreamTier therefore couples a token-bucket rate limiter to a sliding window of query latency percentiles.

When 99th-percentile query latency stays below 8 ms, compaction runs at full configured bandwidth (120 MB/s). If latency exceeds the service target, the scheduler halves the merge rate every 500 ms until headroom recovers, while prioritizing *deletion-heavy* segments whose tombstones inflate scan cost.

## 3. Experimental Evaluation

We evaluated StreamTier on a single 16-core server equipped with 64 GB of RAM and NVMe storage. Three benchmark suites were replayed at 2,500 documents per second alongside concurrent multi-term BM25 queries: *NewsWire* (short breaking articles), *ScholarFeed* (full-length academic papers), and *WikiDelta* (frequent edits with high tombstone ratios).

Against a baseline static-flush engine configured with a 1-second refresh interval, StreamTier reduced median visibility latency from 510 ms to 18 ms and 99th-percentile visibility latency from 1,420 ms to 540 ms. Crucially, read throughput remained stable at 14,300 queries/s during ingestion spikes, whereas the baseline dropped by 28% whenever major merges coincided with peak reads.

Memory overhead stayed within 11% of the raw posting footprint. Inspecting per-tier cache hit rates confirmed that keeping warm segments compressed in memory avoided 84% of random NVMe reads on recently updated terms. On WikiDelta, tombstone-prioritized merging reclaimed deleted postings twice as fast as pure size-tiered compaction.

## 4. Conclusion

Low-latency retrieval over streaming document collections does not require sacrificing query stability. By separating wait-free ingestion from paced background compaction, StreamTier delivers fresh search results with bounded tail latency. Future work will extend the scheduler to distributed shard replicas and hybrid dense-sparse retrieval.

## References

[1] J. Zobel and A. Moffat. Inverted files for text search engines. *ACM Computing Surveys*, 38(2):1-56, 2006.

[2] M. Busch, K. Gade, B. Larson, P. Lok, S. Luckenbill, and J. Lin. Earlybird: Real-time search at Twitter. In *Proc. IEEE ICDE*, pages 1360-1369, 2012.

[3] C. Luo and M. J. Carey. LSM-based storage techniques: A survey. *The VLDB Journal*, 29(1):393-418, 2020.

[4] S. Robertson and H. Zaragoza. The probabilistic relevance framework: BM25 and beyond. *Foundations and Trends in Information Retrieval*, 3(4):333-389, 2009.

[5] H. Patel and R. Nair. Latency-aware compaction scheduling for streaming search clusters. *Journal of Systems Architecture*, 142:102944, 2024.
