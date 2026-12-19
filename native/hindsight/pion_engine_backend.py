# SPDX-License-Identifier: MIT
"""Explicit MemoryEngine compatibility ports over the owned DB facade.

No imports, backend, credential, environment or I/O at construction/module import.
This is not the complete service bootstrap. The caller first verifies the native
schema against HOST core state, assets, model/index policy and request authority.
"""
from __future__ import annotations
import inspect
import math
import weakref
from pion_database import create_database_backend

_BINDINGS=weakref.WeakKeyDictionary()


def _validate_session_callback(callback,engine_class):
    codes={code for code in engine_class.initialize.__code__.co_consts
           if inspect.iscode(code)and code.co_name=='_init_connection'}
    if len(codes)!=1 or not inspect.isfunction(callback)or callback.__code__ not in codes or callback.__globals__ is not engine_class.initialize.__globals__:
        raise ValueError('unowned initialization callback')
    values=inspect.getclosurevars(callback).nonlocals
    if set(values)!={'max_parallel_gather','stmt_timeout_s','text_search_extension','trgm_similarity_threshold'}:
        raise ValueError('unsupported initialization callback closure')
    for key in ('max_parallel_gather','stmt_timeout_s'):
        if type(values[key])is not int or values[key]!=0:
            raise ValueError('uncontrolled parallelism/SQL timer')
    if type(values['text_search_extension'])is not str or values['text_search_extension']!='native':
        raise ValueError('uncontrolled text-search extension')
    threshold=values['trgm_similarity_threshold']
    if type(threshold)is not float or not math.isfinite(threshold)or not 0<=threshold<=1:
        raise ValueError('similarity threshold')


def create_engine_backend(rpc, assert_current, engine_class):
    """Create exactly one owned backend and permit ONLY the pinned engine's
    internal session-settings callback. No arbitrary callback/pool/DSN escape.
    """
    assert_current()
    from hindsight_api.engine.memory_engine import MemoryEngine
    if engine_class is not MemoryEngine:
        raise ValueError('captured pinned MemoryEngine class required')
    import asyncpg
    def postgres_error(sqlstate):
        return asyncpg.PostgresError.new({'C':sqlstate,'M':'controlled SQL request failed'})
    backend=create_database_backend(rpc,assert_current,postgres_error_factory=postgres_error)
    original=backend.initialize
    async def initialize(dsn,*,min_size=1,max_size=1,command_timeout=0,acquire_timeout=0,statement_cache_size=0,init_callback=None):
        assert_current()
        _validate_session_callback(init_callback,MemoryEngine)
        if type(dsn)is not str or dsn!='pion://memory':raise ValueError('private memory alias required')
        if any(type(value)is not int for value in (min_size,max_size,command_timeout,acquire_timeout,statement_cache_size)):
            raise ValueError('pool configuration type')
        await original(dsn,min_size=min_size,max_size=max_size,command_timeout=command_timeout,
                       acquire_timeout=acquire_timeout,statement_cache_size=statement_cache_size)
        async with backend.acquire()as connection:
            await init_callback(connection)
        assert_current()
    backend.initialize=initialize
    return backend


def bind_single_backend(engine_module,backend,assert_current):
    """One-shot constructor port; never initialize a second/read pool.

    Explicitly wired in a private first-party bootstrap, not a plugin registry or
    user override. Return value is a restoration callback for failed construction;
    the caller must not expose another engine while this binding is alive.
    """
    assert_current()
    from hindsight_api.engine import memory_engine
    if engine_module is not memory_engine or getattr(backend,'backend_type',None)!='postgresql':
        raise ValueError('owned backend/module identity')
    if engine_module in _BINDINGS:
        raise RuntimeError('backend constructor binding already owned')
    original=engine_module.create_database_backend
    supplied=False
    def factory(kind):
        nonlocal supplied
        assert_current()
        if supplied or kind!='postgresql':
            raise ValueError('second/backend replacement disabled')
        supplied=True
        return backend
    engine_module.create_database_backend=factory
    _BINDINGS[engine_module]=factory
    restored=False
    def restore():
        nonlocal restored
        if restored:return
        if engine_module.create_database_backend is not factory or _BINDINGS.get(engine_module)is not factory:
            raise RuntimeError('backend factory ownership changed')
        if backend.actual_pending or backend.is_ready:
            raise RuntimeError('backend must actually close before constructor-port release')
        engine_module.create_database_backend=original
        del _BINDINGS[engine_module]
        restored=True
    return restore
