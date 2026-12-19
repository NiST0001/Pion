# SPDX-License-Identifier: MIT
"""Explicit bank-vector DDL policy port for the pinned private engine.

No imports of Hindsight, config/env/files/SQL/models at import or construction.
Does not drop/resize/adopt an index or authorize an admin/migration/repair entry.
The supervisor must separately attest the core-owned stamp and close every
producer; JSON policy/hash/module names are NOT source or permission receipts.
"""
import inspect
import sys
import weakref
from pion_migrations import IndexPolicy

_BINDINGS = weakref.WeakKeyDictionary()
_MODULE = 'hindsight_api.engine.retain.bank_utils'
_HNSW = 'USING hnsw (embedding vector_cosine_ops)'


class IndexPolicyBinding:
    def __init__(self, module, original, guarded, assert_actual_closed):
        self._module, self._original, self._guarded = module, original, guarded
        self._assert_actual_closed = assert_actual_closed
        self._restored = False

    def restore(self):
        if self._restored:
            return
        # Negative cleanup after owner withdrawal uses the captured actual-close
        # port, NOT positive permission, a cancel/ACK or a policy JSON flag.
        _assert_sync(self._assert_actual_closed)
        module = self._module
        if (sys.modules.get(_MODULE) is not module
                or module._vector_index_clause is not self._guarded
                or _BINDINGS.get(module) is not self._guarded):
            raise RuntimeError('bank index policy ownership changed')
        module._vector_index_clause = self._original
        del _BINDINGS[module]
        self._restored = True


def _assert_sync(callback):
    if not callable(callback) or callback() is not None:
        raise RuntimeError('owned synchronous assertion required, not a boolean/Future receipt')


def bind_bank_index_policy(module, policy, assert_current, assert_actual_closed):
    """Bind before any bank operation, after owned migration/catalog attestation.

    Pinned create_bank_vector_indexes and the engine's submit/handle vector
    maintenance gates all read this exact module helper. Exact means no ANN USING
    clause: keep native full vector/cosine SQL, without pretending pgvector is
    ScaNN/global-index mode. HNSW1024 preserves the original helper/algorithm.

    This is deliberately NOT an arbitrary DDL filter or a complete supervisor:
    original admin/migrations/repair functions remain unexposed and must never be
    admitted by the host. The source/operation/config/index binding must be live
    in assert_current; an IndexPolicy instance alone grants nothing.
    """
    _assert_sync(assert_current)
    if (type(policy) is not IndexPolicy or sys.modules.get(_MODULE) is not module
            or getattr(module, '__name__', None) != _MODULE or module in _BINDINGS
            or not callable(assert_actual_closed)):
        raise ValueError('captured bank policy port required')
    original = module._vector_index_clause
    if not callable(original) or inspect.signature(original).parameters:
        raise ValueError('unexpected pinned bank index surface')
    # Revalidate dataclass values without trusting a caller-mutated frozen object.
    checked = IndexPolicy(policy.model_binding, policy.dimensions, policy.search)
    search = checked.search

    def guarded():
        _assert_sync(assert_current)
        if _BINDINGS.get(module) is not guarded or module._vector_index_clause is not guarded:
            raise RuntimeError('bank index policy binding changed')
        if module.get_config().vector_extension != 'pgvector':
            raise RuntimeError('unadmitted vector extension/configuration change')
        if search == 'exact':
            return None
        clause = original()
        if clause != _HNSW:
            raise RuntimeError('unexpected native HNSW policy')
        return clause

    _assert_sync(assert_current)
    module._vector_index_clause = guarded
    _BINDINGS[module] = guarded
    return IndexPolicyBinding(module, original, guarded, assert_actual_closed)
