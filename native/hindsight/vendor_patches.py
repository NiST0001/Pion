# SPDX-License-Identifier: MIT
"""Pure, exact-input vendor patch operations. No filesystem access at import/call.

Only the resource builder may publish the returned bytes into a new staging tree.
Neither the path/hash nor this helper authenticates a runtime operation or caller.
"""
import hashlib

LOCAL_DEVICE_PATH = 'engine/local_device.py'
LOCAL_DEVICE_INPUT_SHA256 = '5fd8a40c946e96c990cab20dd9987a22b4d039f004830ecf5bfeafb6c20ce758'
_OLD = b'''        libc_path = ctypes.util.find_library("c")
        if libc_path is None:
            return lambda: None
        try:
            libc = ctypes.CDLL(libc_path)
'''
_NEW = b'''        # Pion: libc is already linked into this process. Do not discover
        # libraries by spawning ldconfig/cc during an engine-module import.
        try:
            libc = ctypes.CDLL(None)
'''

IPV6_PATH = 'python-packages/urllib3/util/connection.py'
IPV6_INPUT_SHA256 = '2633bbdb69731e5ccb5cf4e4afd65605d86c7979cc5633126f50c92d5ad74a74'
_IPV6_OLD = b'HAS_IPV6 = _has_ipv6("::1")'
_IPV6_NEW = b'HAS_IPV6 = False  # Pion memory runtime: fixed IPv4 loopback, no import-time bind probe.'


LLM_WRAPPER_PATH = 'engine/llm_wrapper.py'
LLM_WRAPPER_INPUT_SHA256 = '5e53269f8e39027d22fc198c52b754b1569f717d2e137e02f1de31e2de6f51a1'
GEMINI_CONTEXT_PATH = 'engine/providers/gemini_llm.py'
GEMINI_CONTEXT_INPUT_SHA256 = 'bc60ecc26214f08c7c1021107f302e2892d2ea16e7e81eabb823cac36273f0c4'
_CONTEXT_IMPORT = b'from .providers.gemini_llm import _safety_settings_ctx'
_CONTEXT_SHARED_IMPORT = b'from pion_provider_context import _safety_settings_ctx'
_CONTEXT_DEFINITION = b'_safety_settings_ctx: ContextVar[list | None] = ContextVar("gemini_safety_settings", default=None)'


def _replace_wrapper_context(original):
    if original.count(_CONTEXT_IMPORT) != 2:
        raise ValueError('unexpected configured provider context imports')
    return original.replace(_CONTEXT_IMPORT, _CONTEXT_SHARED_IMPORT)


def _replace_gemini_context(original):
    if original.count(_CONTEXT_DEFINITION) != 1 or original.count(b'from contextvars import ContextVar\n') != 1:
        raise ValueError('unexpected shared provider context definition')
    return original.replace(b'from contextvars import ContextVar\n', b'', 1).replace(_CONTEXT_DEFINITION, _CONTEXT_SHARED_IMPORT, 1)


def _replace_ipv6_probe(original):
    if type(original) is not bytes or original.count(_IPV6_OLD) != 1:
        raise ValueError('unexpected IPv6 probe patch input')
    return original.replace(_IPV6_OLD, _IPV6_NEW, 1)


def _replace_heap_lookup(original):
    if type(original) is not bytes or original.count(_OLD) != 1:
        raise ValueError('unexpected heap-trim patch input')
    return original.replace(_OLD, _NEW, 1)


def apply_vendor_patch(relative_path, original):
    """Check the fixed complete upstream input, then return bytes plus provenance."""
    specs = {
        LLM_WRAPPER_PATH: (LLM_WRAPPER_INPUT_SHA256, _replace_wrapper_context,
                           'Import the same fixed shared ContextVar without eagerly importing an unused Gemini/Google SDK; retain token set/reset, tracing and provider calls.'),
        GEMINI_CONTEXT_PATH: (GEMINI_CONTEXT_INPUT_SHA256, _replace_gemini_context,
                              'Share the exact original safety ContextVar with the configured wrapper; no provider, default, cache or authorization change.'),
        LOCAL_DEVICE_PATH: (LOCAL_DEVICE_INPUT_SHA256, _replace_heap_lookup,
                            'current-process malloc_trim lookup; no import-time subprocess/path discovery; algorithms unchanged'),
        IPV6_PATH: (IPV6_INPUT_SHA256, _replace_ipv6_probe,
                    'IPv4-only memory-runtime dependency; disable import-time IPv6 bind probe; no algorithm changes'),
    }
    spec = specs.get(relative_path)
    if spec is None or type(original) is not bytes or hashlib.sha256(original).hexdigest() != spec[0]:
        raise ValueError('untrusted vendor patch input')
    patched = spec[1](original)
    return patched, {'inputPath':relative_path, 'inputSha256':spec[0],
                     'outputSha256':hashlib.sha256(patched).hexdigest(), 'purpose':spec[2]}
