"""Drawing clustering: same groups as comparing every pair, without the cost."""

from __future__ import annotations

import random
import time

from folio_images.report import Rect
from folio_images.vector import CLUSTER_GAP, _cluster_drawings, _DrawingItem


def _item(x0: float, y0: float, x1: float, y1: float) -> _DrawingItem:
    return _DrawingItem(
        bbox=Rect(x0, y0, x1, y1),
        is_thin_rule=False,
        is_filled_shape=True,
        is_stroked_box=False,
        n_curves=0,
        n_diag_lines=0,
        n_hv_lines=0,
        item_count=1,
    )


def _pairwise(items: list[_DrawingItem], gap: float) -> list[list[_DrawingItem]]:
    group = list(range(len(items)))
    for i in range(len(items)):
        for j in range(i + 1, len(items)):
            if group[i] != group[j] and items[i].bbox.gap_to(items[j].bbox) <= gap:
                old, new = group[j], group[i]
                group = [new if g == old else g for g in group]
    out: dict[int, list[_DrawingItem]] = {}
    for idx, g in enumerate(group):
        out.setdefault(g, []).append(items[idx])
    return list(out.values())


def test_clusters_match_pairwise_comparison() -> None:
    rng = random.Random(7)
    for _ in range(60):
        items = []
        for _ in range(rng.randint(0, 60)):
            x, y = rng.uniform(-20, 600), rng.uniform(-20, 780)
            w, h = rng.choice([(0.5, 90), (200, 0.4), (3, 3), (30, 20)])
            items.append(_item(x, y, x + w, y + h))
        assert _cluster_drawings(items) == _pairwise(items, CLUSTER_GAP)


def test_clusters_drawings_exactly_one_gap_apart() -> None:
    near = [_item(0, 0, 14, 14), _item(14 + CLUSTER_GAP, 0, 40, 14)]
    far = [_item(0, 0, 14, 14), _item(14.1 + CLUSTER_GAP, 0, 40, 14)]
    assert len(_cluster_drawings(near)) == 1
    assert len(_cluster_drawings(far)) == 2


def test_huge_plot_is_clustered_quickly() -> None:
    rng = random.Random(1)
    items = [
        _item(x, y, x + 2, y + 2)
        for x, y in ((rng.uniform(100, 400), rng.uniform(100, 300)) for _ in range(40_000))
    ]
    start = time.perf_counter()
    assert len(_cluster_drawings(items)) == 1
    assert time.perf_counter() - start < 10
