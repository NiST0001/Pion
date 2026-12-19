# SPDX-License-Identifier: MIT
"""Recorded lazy public exports for the fixed Hindsight providers package.

Apply only after matching the complete upstream input digest in vendor-patches.
Do not import unrelated provider SDKs just to inspect OpenAICompatibleLLM's type.
Provider selection/algorithms are unchanged; the owned bootstrap separately binds
and authorizes the Pion gateway construction port. This marker does not authorize.
"""
from importlib import import_module

_PION_PROVIDERS_LAZY_V1 = True
_EXPORTS = {
    'AnthropicLLM': 'anthropic_llm',
    'ClaudeCodeLLM': 'claude_code_llm',
    'CodexLLM': 'codex_llm',
    'CursorLLM': 'cursor_llm',
    'FireworksLLM': 'fireworks_llm',
    'GeminiLLM': 'gemini_llm',
    'GitHubCopilotLLM': 'github_copilot_llm',
    'LlamaCppLLM': 'llamacpp_llm',
    'LiteLLMLLM': 'litellm_llm',
    'LiteLLMRouterLLM': 'litellm_router_llm',
    'MockLLM': 'mock_llm',
    'NoneLLM': 'none_llm',
    'OpenAICompatibleLLM': 'openai_compatible_llm',
    'OpenAIResponsesLLM': 'openai_responses_llm',
}
__all__ = list(_EXPORTS)


def __getattr__(name):
    module = _EXPORTS.get(name)
    if module is None:
        raise AttributeError(name)
    value = getattr(import_module('.'+module, __name__), name)
    globals()[name] = value
    return value


def __dir__():
    return sorted(__all__)
