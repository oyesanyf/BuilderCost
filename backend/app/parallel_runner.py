from __future__ import annotations

import asyncio
import atexit
import functools
import os
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from typing import Any, Callable, Iterable, TypeVar

T = TypeVar("T")
R = TypeVar("R")

_MAX_PROCESS_WORKERS = max(2, min(8, (os.cpu_count() or 4)))
_MAX_IO_WORKERS = max(4, min(16, (os.cpu_count() or 4) * 2))

_PROCESS_POOL: ProcessPoolExecutor | None = None
_THREAD_POOL: ThreadPoolExecutor | None = None
_SEARCH_POOL: ThreadPoolExecutor | None = None


def get_worker_counts() -> dict[str, int]:
    return {
        "cpu_count": os.cpu_count() or 4,
        "process_workers": _MAX_PROCESS_WORKERS,
        "io_workers": _MAX_IO_WORKERS,
    }


def get_process_pool() -> ProcessPoolExecutor:
    global _PROCESS_POOL
    if _PROCESS_POOL is None:
        _PROCESS_POOL = ProcessPoolExecutor(max_workers=_MAX_PROCESS_WORKERS)
    return _PROCESS_POOL


def get_thread_pool() -> ThreadPoolExecutor:
    global _THREAD_POOL
    if _THREAD_POOL is None:
        _THREAD_POOL = ThreadPoolExecutor(max_workers=_MAX_IO_WORKERS, thread_name_prefix="bc-io")
    return _THREAD_POOL


def get_search_pool() -> ThreadPoolExecutor:
    """Dedicated pool for blocking external web searches so slow scrapers never starve diagram/room I/O."""
    global _SEARCH_POOL
    if _SEARCH_POOL is None:
        _SEARCH_POOL = ThreadPoolExecutor(max_workers=12, thread_name_prefix="bc-search")
    return _SEARCH_POOL


def _shutdown_pools() -> None:
    global _PROCESS_POOL, _THREAD_POOL, _SEARCH_POOL
    for pool in (_PROCESS_POOL, _THREAD_POOL, _SEARCH_POOL):
        if pool is not None:
            try:
                pool.shutdown(wait=False, cancel_futures=True)
            except Exception:
                pass
    _PROCESS_POOL = None
    _THREAD_POOL = None
    _SEARCH_POOL = None


atexit.register(_shutdown_pools)


def map_multiprocess(fn: Callable[[T], R], items: Iterable[T], *, min_parallel_items: int = 4) -> list[R]:
    """Run CPU-bound tasks across multiple OS worker processes, falling back cleanly if spawn fails."""
    item_list = list(items)
    if not item_list:
        return []
    if len(item_list) < min_parallel_items:
        return [fn(x) for x in item_list]
    try:
        pool = get_process_pool()
        return list(pool.map(fn, item_list))
    except Exception:
        # Graceful fallback (e.g., restricted environments or non-picklable callables)
        pool_t = get_thread_pool()
        return list(pool_t.map(fn, item_list))


async def run_in_process_pool(fn: Callable[..., R], *args: Any) -> R:
    """Run a picklable CPU-bound callable in the shared ProcessPoolExecutor from async code."""
    loop = asyncio.get_running_loop()
    try:
        return await loop.run_in_executor(get_process_pool(), fn, *args)
    except Exception:
        return await loop.run_in_executor(get_thread_pool(), fn, *args)


async def run_in_io_pool(fn: Callable[..., R], *args: Any, **kwargs: Any) -> R:
    """Run diagram/room/file I/O in the dedicated internal ThreadPoolExecutor."""
    loop = asyncio.get_running_loop()
    call = functools.partial(fn, *args, **kwargs) if kwargs else functools.partial(fn, *args)
    return await loop.run_in_executor(get_thread_pool(), call)


async def run_in_search_pool(fn: Callable[..., R], *args: Any, **kwargs: Any) -> R:
    """Run blocking third-party search SDKs in an isolated pool so slow scrapers cannot starve internal I/O."""
    loop = asyncio.get_running_loop()
    call = functools.partial(fn, *args, **kwargs) if kwargs else functools.partial(fn, *args)
    return await loop.run_in_executor(get_search_pool(), call)
