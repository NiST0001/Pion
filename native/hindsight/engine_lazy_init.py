# SPDX-License-Identifier: MIT
"""Pion's recorded lazy-export patch for the pinned Hindsight engine/__init__.py.

Upstream: vectorize-io/hindsight v1.0.0, 39c65ffe2f140d0c84cee58566cad8900c5b9908.
The original engine package eagerly imports MemoryEngine/providers on ANY db.base
import. Runtime packaging copies THIS reviewed file only after checking that exact
upstream input and records before/after hashes. Never edit the downloaded source tree
or patch an installed user package in place. Root LICENSE/NOTICE remain in the bundle.

Exports are unchanged; algorithms, SQL, providers and model selection are not replaced.
This compatibility marker is not provenance or authorization. A trusted release digest
and private host bootstrap gates remain mandatory before importing any vendor module.
"""
from importlib import import_module

_PION_ENGINE_LAZY_V1 = True
_EXPORTS = {}
for _module, _names in (
    ("cross_encoder", ("CrossEncoderModel", "LocalSTCrossEncoder", "RemoteTEICrossEncoder")),
    ("db_utils", ("acquire_with_retry",)),
    ("embeddings", ("Embeddings", "LocalSTEmbeddings", "RemoteTEIEmbeddings")),
    ("llm_wrapper", ("LLMConfig",)),
    ("memory_engine", ("MemoryEngine", "UnqualifiedTableError", "fq_table", "get_current_schema", "validate_sql_schema")),
    ("response_models", ("MemoryFact", "RecallResult", "ReflectResult")),
    ("search.trace", ("EntryPoint", "NodeVisit", "QueryInfo", "SearchPhaseMetrics", "SearchSummary", "SearchTrace", "WeightComponents")),
    ("search.tracer", ("SearchTracer",)),
):
    for _name in _names:
        _EXPORTS[_name] = ("." + _module, _name)
__all__ = [
    "MemoryEngine", "acquire_with_retry", "Embeddings", "LocalSTEmbeddings", "RemoteTEIEmbeddings",
    "CrossEncoderModel", "LocalSTCrossEncoder", "RemoteTEICrossEncoder", "SearchTrace", "SearchTracer",
    "EntryPoint", "NodeVisit", "QueryInfo", "SearchPhaseMetrics", "SearchSummary",
    "WeightComponents", "LLMConfig", "RecallResult", "ReflectResult", "MemoryFact", "fq_table",
    "get_current_schema", "validate_sql_schema", "UnqualifiedTableError",
]


def __getattr__(name):
    if name not in _EXPORTS:
        raise AttributeError(name)
    module, attribute = _EXPORTS[name]
    value = getattr(import_module(module, __name__), attribute)
    globals()[name] = value
    return value


def __dir__():
    return sorted(__all__)
