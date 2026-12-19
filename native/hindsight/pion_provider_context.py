# SPDX-License-Identifier: MIT
"""Shared fixed upstream per-call context, without importing a provider SDK.

Both the configured wrapper and pinned Gemini source import this SAME ContextVar.
Only import coupling changes; token-based set/reset and default semantics remain
upstream-identical. This neither enables Gemini nor grants model permission.
"""
from contextvars import ContextVar

_safety_settings_ctx: ContextVar[list | None] = ContextVar('gemini_safety_settings', default=None)
