# SPDX-License-Identifier: MIT
"""Offline, duck-typed Hindsight Embeddings/CrossEncoderModel adapters.

Import/construction is stdlib-only and does not inspect a directory or environment.
No upstream app, SentenceTransformer modules, provider factory, downloads or retry.
The caller must be a supervised, dependency-pinned host bootstrap (not model-dir
code). A plan/hash/token is DATA, not authorization or official provenance.

load_gate(plan, receipt, admission, estimate, phase) is a REQUIRED synchronous
host callback: return literal True only after current authorization, exact revision,
model identity, immutable directory/file receipt and resource admission are checked.
The host must keep files stable throughout load/use; before/after checks alone are
not an OS sandbox or a defense against concurrent malicious filesystem mutation.
The callback is repeated before inspection, before/after load and every operation.
No receipt implementation or trust policy is invented here.

Only transformer inference is adapted. Hindsight retrieval/ranking algorithms,
SQL, index creation/reindex and supervision remain with their existing owners.
close joins local threads; it says NOTHING about external SQL/provider billing.
"""
from __future__ import annotations

import asyncio
import json
import math
import re
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from types import MappingProxyType

_QUERY = "Instruct: Given a question, retrieve passages that answer the question\nQuery: "
# Fixed builtin classes and conservative parameter ceilings (not measured RSS).
_PROFILES = {
    "Qwen/Qwen3-Embedding-8B": ("embedding", "qwen3", "Qwen3Model", "Qwen3Config", "qwen2", 4096, 32768, "last-nonpadding", 12_000_000_000, 36, 32, 16384, 200000),
    "BAAI/bge-m3": ("embedding", "xlm-roberta", "XLMRobertaModel", "XLMRobertaConfig", "xlm-roberta", 1024, 8192, "cls", 650_000_000, 24, 16, 4096, 260000),
    "BAAI/bge-reranker-v2-m3": ("reranker", "xlm-roberta", "XLMRobertaForSequenceClassification", "XLMRobertaConfig", "xlm-roberta", 1024, 8192, "single-logit", 650_000_000, 24, 16, 4096, 260000),
    "cross-encoder/mmarco-mMiniLMv2-L12-H384-v1": ("reranker", "bert", "BertForSequenceClassification", "BertConfig", "bert", 384, 512, "single-logit", 150_000_000, 12, 12, 1536, 130000),
}


@dataclass(frozen=True)
class HostAdmission:
    """Explicit CPU settings; no auto GPU, quantization or precision fallback.

    memory_budget_bytes must cover the conservative estimate, but is NOT a hard
    RSS limit. A real process/cgroup budget and host admission are still required.
    Even BF16 8B weights alone exceed 6 GiB; a 6 GiB admission is rejected.
    """
    device: str
    dtype: str
    batch_size: int
    max_tokens: int
    max_inputs: int
    max_input_characters: int
    max_pending: int
    memory_budget_bytes: int


def _integer(value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError("invalid bounded integer")
    return value


def _freeze(value):
    if type(value) is dict:
        return MappingProxyType({k: _freeze(v) for k, v in value.items()})
    return value


def _copy_plan(value, depth=0):
    # Do not invoke caller __deepcopy__/mapping/accessor hooks while copying data.
    if type(value) in (str, int, bool, type(None)):
        return value
    if type(value) is not dict or depth > 2 or len(value) > 32:
        raise ValueError("invalid loading plan data")
    result = {}
    for key, item in value.items():
        if type(key) is not str:
            raise ValueError("invalid loading plan key")
        result[key] = _copy_plan(item, depth + 1)
    return result


def _plan(value):
    p = _copy_plan(value)
    if type(p) is not dict or set(p) != {"version", "configurationRevision", "embedding", "reranker"}:
        raise ValueError("invalid loading plan")
    if type(p["version"]) is not int or p["version"] != 1:
        raise ValueError("unsupported plan version")
    _integer(p["configurationRevision"], 0, 2**53 - 1)
    for role in ("embedding", "reranker"):
        part = p[role]
        if type(part) is not dict:
            raise ValueError("invalid model plan")
        if role == "reranker" and part == {"version": 1, "modelId": "rrf"} and type(part["version"]) is int:
            continue
        model_id = part.get("modelId")
        profile = _PROFILES.get(model_id) if type(model_id) is str else None
        if profile is None or profile[0] != role:
            raise ValueError("unsupported model profile")
        expected = {"version": 1, "modelId": part["modelId"], "format": "safetensors",
                    "dim": profile[5] if role == "embedding" else 1,
                    "pooling": profile[7], "maxTokens": profile[6],
                    "queryPrefix": _QUERY if profile[1] == "qwen3" else "", "passagePrefix": ""}
        if role == "embedding":
            expected.update(normalize=True, denseOnly=True)
        else:
            expected["modelClass"] = profile[2]
        if set(part) != set(expected) | {"directory", "fingerprint"}:
            raise ValueError("unexpected model plan fields")
        if any(type(part[k]) is not type(v) or part[k] != v for k, v in expected.items()):
            raise ValueError("profile semantics cannot be overridden")
        directory = part["directory"]
        if type(directory) is not str or not 1 <= len(directory) <= 4096 or "\x00" in directory or not Path(directory).is_absolute():
            raise ValueError("explicit absolute local directory required")
        if type(part["fingerprint"]) is not str or not re.fullmatch("[a-f0-9]{64}", part["fingerprint"]):
            raise ValueError("invalid fingerprint")
    return _freeze(p)


def _admission(value, profile):
    if type(value) is not HostAdmission or value.device != "cpu" or value.dtype not in ("float32", "bfloat16"):
        raise ValueError("explicit supported host admission required")
    _integer(value.batch_size, 1, 8)
    _integer(value.max_tokens, 2, profile[6])
    _integer(value.max_inputs, 1, 128)
    _integer(value.max_input_characters, 1, 1024 * 1024)
    _integer(value.max_pending, 1, 2)
    _integer(value.memory_budget_bytes, 1, 2**53 - 1)
    weight_bytes = profile[8] * (4 if value.dtype == "float32" else 2)
    # Includes duplicate weight/loading buffers and eager quadratic attention plus
    # a generous activation/workspace reserve. This is admission arithmetic only.
    attention = value.batch_size * profile[10] * value.max_tokens**2 * 4
    activations = value.batch_size * value.max_tokens * profile[5] * profile[9] * 32
    estimated = weight_bytes * 3 + attention * 4 + activations + 1024**3
    if value.memory_budget_bytes < estimated:
        raise ValueError("host resource admission insufficient (estimate is not an RSS hard limit)")
    return MappingProxyType({"parameterCeiling": profile[8], "weightBytes": weight_bytes,
                             "estimatedWorkingBytes": estimated, "rssHardLimit": False})


def _no_hooks(value):
    if type(value) is dict:
        if any(k in value for k in ("auto_map", "quantization_config", "quantization", "load_in_4bit", "load_in_8bit", "quant_method", "peft_type", "adapter_config")):
            raise ValueError("custom code, quantization and adapters are unsupported")
        for item in value.values():
            _no_hooks(item)
    elif type(value) is list:
        for item in value:
            _no_hooks(item)


def _json_file(path):
    # Called only inside explicitly admitted initialization. The host receipt owns
    # full-tree safetensors/profile integrity; these are defense-in-depth checks.
    if path.is_symlink() or not path.is_file():
        raise ValueError("missing or linked model configuration")
    def unique(items):
        result = {}
        for key, value in items:
            if key in result:
                raise ValueError("duplicate model configuration key")
            result[key] = value
        return result
    with path.open("rb") as stream:
        data = stream.read(1024 * 1024 + 1)
    if len(data) > 1024 * 1024:
        raise ValueError("model configuration too large")
    result = json.loads(data, object_pairs_hook=unique)
    if type(result) is not dict:
        raise ValueError("invalid model configuration")
    _no_hooks(result)
    return result


def _checked_config(directory, profile, role):
    root = Path(directory)
    if root.is_symlink() or not root.is_dir():
        raise ValueError("invalid local model directory")
    if (root / "adapter_config.json").exists() or (root / "adapter_config.json").is_symlink():
        raise ValueError("PEFT adapters are unsupported")
    config = _json_file(root / "config.json")
    tokenizer = _json_file(root / "tokenizer_config.json")
    allowed_tokenizers = {"qwen2": {"Qwen2Tokenizer", "Qwen2TokenizerFast"},
                          "xlm-roberta": {"XLMRobertaTokenizer", "XLMRobertaTokenizerFast"},
                          "bert": {"BertTokenizer", "BertTokenizerFast"}}[profile[4]]
    if tokenizer.get("tokenizer_class") not in allowed_tokenizers | {None}:
        raise ValueError("unsupported tokenizer class")
    if config.get("model_type") != profile[1] or config.get("architectures") != [profile[2]]:
        raise ValueError("model architecture mismatch")
    if config.get("hidden_size") != profile[5]:
        raise ValueError("model hidden size mismatch")
    _integer(config.get("num_hidden_layers"), 1, profile[9])
    _integer(config.get("num_attention_heads"), 1, profile[10])
    _integer(config.get("intermediate_size"), 1, profile[11])
    _integer(config.get("vocab_size"), 1, profile[12])
    # Bound learned position/token-type tables as well as transformer blocks;
    # otherwise a tiny declared profile could allocate unadmitted giant tables.
    _integer(config.get("max_position_embeddings"), profile[6], 131072 if profile[1] == "qwen3" else profile[6] + 2)
    _integer(config.get("type_vocab_size", 2), 1, 2)
    if profile[1] == "qwen3":
        _integer(config.get("num_key_value_heads"), 1, config["num_attention_heads"])
        _integer(config.get("head_dim", 128), 1, 128)
    if role == "reranker":
        # Serialized configs may encode num_labels only via id2label.
        labels = config.get("id2label", {"0": "LABEL_0"})
        if type(labels) is not dict or set(labels) != {"0"} or config.get("num_labels", len(labels)) != 1:
            raise ValueError("single-logit reranker required")
    config["use_cache"] = False
    return config


def _last_nonpadding(hidden, mask, torch):
    # Correct for left, right and mixed padding: sum(mask)-1 alone fails left pad.
    positions = torch.arange(mask.shape[1], device=mask.device).expand_as(mask)
    last = positions.masked_fill(mask == 0, -1).max(dim=1).values
    return hidden[torch.arange(hidden.shape[0], device=hidden.device), last]


class _LocalModel:
    def __init__(self, plan, role, *, verified_receipt, load_gate, admission):
        if not callable(load_gate) or verified_receipt is None:
            raise ValueError("host load authorization and live receipt callback required")
        self._plan = _plan(plan)
        self._part = self._plan[role]
        self._role = role
        if self._part["modelId"] == "rrf":
            raise ValueError("RRF uses the upstream passthrough, not a model loader")
        self._profile = _PROFILES[self._part["modelId"]]
        self._estimate = _admission(admission, self._profile)
        self._admission = admission
        self._receipt = verified_receipt
        self._load_gate = load_gate
        self._lock = threading.RLock()
        self._executor = None
        self._futures = set()
        self._init_future = None
        self._close_thread = None
        self._close_error = None
        self._closing = False
        self._closed = False
        self._ready = False
        self._model = self._tokenizer = self._torch = None

    @property
    def provider_name(self):
        return "local"

    @property
    def primary_provider_name(self):
        return self.provider_name

    @property
    def blocking_init(self):
        return False  # initialize itself offloads; do not add upstream executor work.

    @property
    def actual_pending(self):
        with self._lock:
            return bool(self._futures) or (self._closing and not self._closed)

    @property
    def closed(self):
        with self._lock:
            return self._closed

    def _gate(self, phase):
        with self._lock:
            if self._closing:
                raise RuntimeError("model admission closed")
        if self._load_gate(self._plan, self._receipt, self._admission, self._estimate, phase) is not True:
            raise PermissionError("host load authorization or file receipt rejected")

    def _settled(self, future):
        with self._lock:
            self._futures.discard(future)

    def _submit(self, function, *args):
        # Must hold _lock. Bound queued AND running work, not just worker count.
        if self._closing:
            raise RuntimeError("model admission closed")
        if len(self._futures) >= self._admission.max_pending:
            raise RuntimeError("model executor busy")
        if self._executor is None:
            self._executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="pion-local-model")
        future = self._executor.submit(function, *args)
        self._futures.add(future)
        future.add_done_callback(self._settled)
        return future

    @staticmethod
    async def _wait(future):
        wrapped = asyncio.wrap_future(future)
        waiter = asyncio.get_running_loop().create_future()
        def relay(done):
            # A cancelled observer never cancels the real executor Future. Retrieve
            # late failures without a detached shield's unhandled-error callback;
            # live waiters still receive the exact exception. close independently
            # joins the owned real futures/threads and never trusts this observer.
            error = None if done.cancelled() else done.exception()
            if waiter.done():
                return
            if done.cancelled():
                waiter.cancel()
            elif error is not None:
                waiter.set_exception(error)
            else:
                waiter.set_result(done.result())
        wrapped.add_done_callback(relay)
        return await waiter

    async def initialize(self):
        with self._lock:
            if self._closing:
                raise RuntimeError("model admission closed")
            if self._init_future is None:
                self._init_future = self._submit(self._initialize_sync)
            future = self._init_future
        # One shared initialization, including sticky failure: no automatic retry.
        await self._wait(future)

    def _initialize_sync(self):
        self._gate("before-inspection")
        config_data = _checked_config(self._part["directory"], self._profile, self._role)
        self._gate("before-load")
        # Fixed builtin imports only, after authorization. Never import from plan,
        # user directory, environment, ST modules.json or upstream complete app.
        import torch
        from transformers import (AutoTokenizer, BertConfig, BertForSequenceClassification,
                                  Qwen3Config, Qwen3Model, XLMRobertaConfig,
                                  XLMRobertaForSequenceClassification, XLMRobertaModel)
        classes = {"Qwen3Model": (Qwen3Config, Qwen3Model),
                   "XLMRobertaModel": (XLMRobertaConfig, XLMRobertaModel),
                   "XLMRobertaForSequenceClassification": (XLMRobertaConfig, XLMRobertaForSequenceClassification),
                   "BertForSequenceClassification": (BertConfig, BertForSequenceClassification)}
        config_class, model_class = classes[self._profile[2]]
        config = config_class.from_dict(config_data)
        if self._role == "reranker" and config.num_labels != 1:
            raise ValueError("single-logit reranker required")
        tokenizer = AutoTokenizer.from_pretrained(
            self._part["directory"], config=config, tokenizer_type=self._profile[4],
            local_files_only=True, trust_remote_code=False, use_fast=True)
        if not tokenizer.is_fast:
            raise ValueError("fast builtin tokenizer required")
        tokenizer.padding_side = "right"
        tokenizer.truncation_side = "right"
        if tokenizer.pad_token_id is None:
            raise ValueError("explicit model padding token required")
        # Do not inherit a library caller's ambient default GPU device either.
        with torch.device("cpu"):
            model = model_class.from_pretrained(
                self._part["directory"], config=config, local_files_only=True,
                trust_remote_code=False, use_safetensors=True, attn_implementation="eager",
                torch_dtype=torch.float32 if self._admission.dtype == "float32" else torch.bfloat16,
                low_cpu_mem_usage=False, device_map=None)
        model.to("cpu")
        # Same CPU safetensors alignment hazard noted by the pinned upstream:
        # a valid file can map at an offset not aligned to dtype width. clone
        # only affected tensors (the admission includes weight-copy headroom).
        for tensor in (*model.parameters(), *model.buffers()):
            if tensor.is_meta:
                raise ValueError("unmaterialized model tensor")
            if tensor.data_ptr() % tensor.element_size():
                tensor.data = tensor.data.clone()
        model.eval()
        self._gate("after-load")
        with self._lock:
            if self._closing:
                raise RuntimeError("model admission closed during initialization")
            self._torch, self._tokenizer, self._model = torch, tokenizer, model
            self._ready = True

    def _inputs(self, values, pairs=False):
        if type(values) is not list or len(values) > self._admission.max_inputs:
            raise ValueError("input count exceeded")
        result, characters = [], 0
        for value in values:
            texts = value if pairs else (value,)
            if pairs and (type(value) not in (tuple, list) or len(value) != 2):
                raise ValueError("query-document pairs required")
            for text in texts:
                if type(text) is not str:
                    raise ValueError("text inputs required")
                characters += len(text)
                if characters > self._admission.max_input_characters:
                    raise ValueError("input characters exceeded")
            result.append(tuple(texts) if pairs else value)
        return result

    async def _run(self, values, pairs=False):
        values = self._inputs(values, pairs)
        with self._lock:
            if self._closing or not self._ready:
                raise RuntimeError("model not initialized or admission closed")
            future = self._submit(self._infer_sync, values, pairs)
        return await self._wait(future)

    def _tokens(self, values, pairs):
        # Fixed profile truncation is part of index identity. A lower operational
        # token admission REJECTS long inputs below; it must not silently change
        # embeddings by truncating at a different length with the same fingerprint.
        kwargs = dict(padding=True, truncation=True, max_length=self._part["maxTokens"], return_tensors="pt")
        encoded = self._tokenizer([v[0] for v in values], [v[1] for v in values], **kwargs) if pairs else self._tokenizer(values, **kwargs)
        encoded = {k: v.to("cpu") for k, v in encoded.items() if k in ("input_ids", "attention_mask", "token_type_ids")}
        mask = encoded.get("attention_mask")
        ids = encoded.get("input_ids")
        if mask is None or ids is None or len(mask.shape) != 2 or tuple(mask.shape) != tuple(ids.shape):
            raise ValueError("invalid tokenizer mask")
        if mask.shape[0] != len(values) or not 1 <= mask.shape[1] <= self._admission.max_tokens:
            raise ValueError("token budget exceeded")
        if not bool(((mask == 0) | (mask == 1)).all().item()) or not bool((mask.sum(dim=1) > 0).all().item()):
            raise ValueError("empty or nonbinary tokenizer mask")
        if self._part["pooling"] == "cls" and not bool((mask[:, 0] == 1).all().item()):
            raise ValueError("CLS must not be padding")
        return encoded

    def _infer_sync(self, values, pairs):
        torch = self._torch
        self._gate("before-inference")
        result = []
        with torch.inference_mode():
            for start in range(0, len(values), self._admission.batch_size):
                self._gate("before-batch")
                batch = values[start:start + self._admission.batch_size]
                encoded = self._tokens(batch, pairs)
                output = self._model(**encoded, return_dict=True)
                if pairs:
                    tensor = output.logits
                    if tuple(tensor.shape) != (len(batch), 1):
                        raise ValueError("single-logit output required")
                    rows = tensor.float().cpu().tolist()
                    if any(not math.isfinite(row[0]) for row in rows):
                        raise ValueError("nonfinite reranker output")
                    result.extend(row[0] for row in rows)
                else:
                    hidden = output.last_hidden_state
                    if tuple(hidden.shape) != (len(batch), encoded["attention_mask"].shape[1], self._part["dim"]):
                        raise ValueError("embedding output shape mismatch")
                    pooled = hidden[:, 0] if self._part["pooling"] == "cls" else _last_nonpadding(hidden, encoded["attention_mask"], torch)
                    pooled = pooled.float()
                    norms = pooled.norm(p=2, dim=1, keepdim=True)
                    if not bool(torch.isfinite(pooled).all().item()) or not bool((norms > 0).all().item()) or not bool(torch.isfinite(norms).all().item()):
                        raise ValueError("nonfinite or zero embedding output")
                    rows = (pooled / norms).cpu().tolist()
                    if any(not math.isfinite(x) for row in rows for x in row):
                        raise ValueError("nonfinite normalized output")
                    result.extend(rows)
        self._gate("after-inference")
        return result

    def _join_executor(self):
        try:
            # Admission was closed under the same lock as submission. shutdown joins
            # ALL actual futures/threads, including init and cancelled async waiters.
            if self._executor is not None:
                self._executor.shutdown(wait=True, cancel_futures=False)
            self._model = self._tokenizer = self._torch = None
            self._init_future = None  # release sticky initialization tracebacks only after join
            self._ready = False
        except BaseException as exc:
            self._close_error = exc  # sticky unknown, never ACK/reopen/retry cleanup

    async def close(self):
        with self._lock:
            if self._closed:
                return
            self._closing = True
            if self._close_thread is None:
                self._close_thread = threading.Thread(target=self._join_executor, name="pion-model-close", daemon=False)
                try:
                    self._close_thread.start()
                except BaseException as exc:
                    self._close_error = exc
            thread = self._close_thread
        # Cancel/timeout only stops waiting; thread/Futures stay owned. No timeout
        # clears a slot and no local exit is evidence that external SQL has stopped.
        while thread.is_alive():
            await asyncio.sleep(0.01)
        if self._close_error is not None:
            raise RuntimeError("model close unknown; retain host resources") from self._close_error
        thread.join()  # actual close thread joined before closed/ACK can be observed
        with self._lock:
            self._closed = True


class LocalEmbeddings(_LocalModel):
    tokenizer_encoding = None
    max_concurrent_requests = 1

    def __init__(self, plan, *, verified_receipt, load_gate, admission):
        super().__init__(plan, "embedding", verified_receipt=verified_receipt, load_gate=load_gate, admission=admission)

    @property
    def query_prefix(self):
        return self._part["queryPrefix"]

    @property
    def passage_prefix(self):
        return self._part["passagePrefix"]

    @property
    def dimension(self):
        # Declared profile width, not an assertion that inference/index validation ran.
        return self._part["dim"]

    async def encode(self, texts):
        return await self._run(texts)

    async def encode_query(self, texts):
        texts = self._inputs(texts)
        return await self._run([self.query_prefix + text for text in texts])

    async def encode_documents(self, texts):
        return await self._run(texts)


class LocalCrossEncoder(_LocalModel):
    retry_policy = None
    prunes_candidates = False
    max_tokens_per_candidate = None

    def __init__(self, plan, *, verified_receipt, load_gate, admission):
        super().__init__(plan, "reranker", verified_receipt=verified_receipt, load_gate=load_gate, admission=admission)

    async def predict(self, pairs):
        return await self._run(pairs, pairs=True)


# Explicit RRF selection is returned to the host to select upstream
# RRFPassthroughCrossEncoder. We deliberately do not reimplement its algorithm or
# silently turn a missing/failed neural model into passthrough.
def reranker_requires_model(plan):
    return _plan(plan)["reranker"]["modelId"] != "rrf"
