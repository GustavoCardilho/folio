---
title: Visualizing Retrieval Trade-offs in Hybrid Vector Indexes
authors:
  - David Park
  - Hannah Lindqvist
year: 2025
doi: 10.1234/folio.2025.0118
keywords:
  - vector search
  - hybrid indexing
  - benchmark
  - visualization
lang: en
pages: 3
fonts:
  - Helvetica
  - Helvetica-Bold
  - Helvetica-Oblique
source: en-figures.pdf
tags: [article]
---

# Visualizing Retrieval Trade-offs in Hybrid Vector Indexes

David Park, Hannah Lindqvist

*Systems and Information Retrieval Lab, Pacific Institute of Technology | 2025 | DOI: 10.1234/folio.2025.0118*

> [!abstract] Abstract
> Hybrid vector search engines combine dense embedding graphs with quantized inverted lists to balance recall, latency, and RAM consumption. Choosing operating parameters across these three axes is difficult without clear visual diagnostics. We present a compact evaluation suite that pairs parameter-space heatmaps, throughput profiles, and tabular resource summaries over a one-million passage corpus.

## 1. Introduction

Approximate nearest-neighbor indexes power semantic search across scientific archives and enterprise repositories. While hierarchical navigable small-world (HNSW) graphs achieve strong recall at low latency, their memory footprint scales rapidly with embedding dimensionality. Product quantization reduces storage by an order of magnitude at the cost of coarse distance approximations that require additional candidate probes.

## 2. Spatial Density Heatmap

To expose sensitivity to quantization precision, we sweep probe counts from 4 to 32 alongside quantization bit-widths from 4 to 8 bits per subvector. Figure 1 renders the resulting recall@10 surface as a raster heatmap; brighter cells correspond to higher recall approaching 0.98.

![[assets/visualizing-retrieval-trade-offs-in-hybrid-vector-indexes/fig-1.png]]
*Figure 1: Recall@10 heatmap across probe count (horizontal) and quantization bit-width (vertical).*

## 3. Throughput Comparison

All four index families were tuned to achieve at least 0.94 recall@10 before measuring steady-state throughput under 16 concurrent reader threads. Figure 2 plots the sustained queries per second (QPS). The hybrid index combines an HNSW coarse quantizer with compressed residual lists, achieving 745 QPS.

![[assets/visualizing-retrieval-trade-offs-in-hybrid-vector-indexes/fig-2.png]]
*Figure 2: Sustained query throughput in queries per second for four index configurations at 0.94 recall.*

## 4. Quantitative Summary

Table 1 summarizes offline index build time, median single-query latency, and resident memory usage for the same four configurations on the one-million passage benchmark. Notice that Hybrid cuts memory by 58% relative to HNSW while matching its median latency.

*Table 1: Build time, median query latency, and resident memory across index configurations.*

| Index Type | Build Time (s) | Median Latency (ms) | Memory (MB) |
| --- | ---: | ---: | ---: |
| Flat | 4.2 | 38.6 | 3072 |
| IVF-PQ | 62.5 | 6.4 | 480 |
| HNSW | 184.0 | 2.9 | 4120 |
| Hybrid | 96.8 | 3.1 | 1740 |

## 5. Conclusion

Pairing recall heatmaps with throughput charts and resource tables reveals operating points that single-metric benchmarks conceal. Hybrid quantized graphs provide a balanced default for teams migrating from exhaustive search to sub-5 ms interactive retrieval.

## References

- [1] Y. A. Malkov and D. A. Yashunin. Efficient and robust approximate nearest neighbor search using HNSW graphs. *IEEE TPAMI*, 42(4):824-836, 2020.
- [2] H. Jegou, M. Douze, and C. Schmid. Product quantization for nearest neighbor search. *IEEE TPAMI*, 33(1):117-128, 2011.
- [3] M. Aumuller, E. Bernhardsson, and A. Faithfull. ANN-Benchmarks: A benchmarking tool for approximate nearest neighbor algorithms. *Information Systems*, 87:101374, 2020.
