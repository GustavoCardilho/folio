---
title: Reading Tables Without Guesswork
authors:
  - Claire Moreau
  - Kenji Tanaka
year: 2025
keywords:
  - table recognition
  - document layout
  - translation
lang: en
pages: 2
fonts:
  - Times-Bold
  - Times-Italic
  - Times-Roman
source: en-tables.pdf
tags: [article]
---

# Reading Tables Without Guesswork

Claire Moreau, Kenji Tanaka

*Document Analysis Group, Lakeside University, 2025*

> [!abstract] Abstract
> Tables in scientific articles rarely draw every line of their grid. We study how much of the structure can be recovered from the few rules that are drawn and from the white space shared by all rows, and report results on two typical layouts.

## 1. Introduction

Readers follow the columns of a table without effort, even when only three horizontal lines are printed. Programs that read the same page often lose the empty cells, and every value after them moves to the wrong column.

## 2. Translation Quality

Table 1 compares translation systems by quality and training cost. Several articles report a single language pair, so many cells are empty. The header groups the columns in pairs.

*Table 1: Translation quality and training cost. Empty cells were not reported.*

| System | BLEU EN-DE | BLEU EN-FR | Training cost (FLOPs) EN-DE | Training cost (FLOPs) EN-FR |
| --- | :---: | :---: | :---: | :---: |
| ByteWave [1] | 23.8 | | | |
| Deep Memory [2] | | 39.2 | | 1.0 × 10<sup>20</sup> |
| Recurrent + RL [3] | 24.6 | 39.9 | 2.3 × 10<sup>19</sup> | 1.4 × 10<sup>20</sup> |
| Deep Memory Ensemble [2] | | 40.4 | | 8.0 × 10<sup>20</sup> |
| Folio (base) | 27.3 | 38.1 | **3.3 × 10**<sup>**18**</sup> | **4.1 × 10**<sup>**18**</sup> |
| Folio (large) | **28.4** | **41.8** | 2.3 × 10<sup>19</sup> | |

The large model improves the best published result on both pairs. The base model needs an order of magnitude fewer operations than any recurrent system.

## 3. Size of the Model

Table 2 shows the effect of the number of layers. It is printed without a single line, and only the alignment of the numbers tells the columns apart.

*Table 2: Accuracy, memory, and time per page for models of different sizes.*

| Layers | Accuracy | Memory (MB) | Time (ms) |
| ---: | ---: | ---: | ---: |
| 2 | 81.4 | 96 | 3.1 |
| 4 | 86.0 | 188 | 5.8 |
| 8 | 88.7 | 371 | 11.2 |
| 16 | 88.9 | 740 | 22.5 |

Accuracy stops growing after eight layers, while memory and time keep doubling.

## 4. Conclusion

Rules and white space together are enough to rebuild both layouts. Neither table needs vertical lines, and no value has to be guessed.

## References

- [1] N. Kalb and L. Espeholt. Translation in linear time. 2016.
- [2] J. Zhou and Y. Cao. Deep recurrent models with fast connections. 2016.
- [3] Y. Wu and M. Schuster. Bridging human and machine translation. 2016.
