# SPDX-License-Identifier: MIT
"""Explicit provider-construction port for the private Pion SDK gateway.

Import does not touch models, credentials, environment, network or vendor modules.
A binding NEVER falls through to Hindsight's provider registry, whose eager imports
load unused SDKs. Provider aliases/placeholder values are routing data, not auth.
"""
import asyncio
import inspect
import weakref
from dataclasses import dataclass

_BINDINGS=weakref.WeakKeyDictionary()
PROVIDER='openai'
MODEL='pion-memory'
BASE_URL='pion://model'
PLACEHOLDER_KEY='pion-memory-internal-placeholder'
_THINKING=('off','minimal','low','medium','high','xhigh','max')


@dataclass(frozen=True,slots=True)
class _BoundModelProfile:
    """One captured host operation, not an LLM/bank-configurable model route.

    The tuple is a snapshot, not a reference to mutable command JSON. There is
    deliberately no setter/rebind/default profile and no credential field.
    """
    _values:tuple
    _assert_current:object
    operation:str


def bind_model_profile(model_profile,assert_current,*,operation):
    """Runtime-only: bind Node's already captured command.modelProfile ONCE.

    retain: exact {provider,id,thinking,sampling:'provider-default'} from the
    captured owner. Independent reflect keeps its explicit fixed profile. The
    binding supplies routing only; assert_model_operation/Node still authorize
    the real payload/schema, budget, owner, auth and every actual dispatch.
    """
    assert_current()
    if type(model_profile)is not dict or set(model_profile)!={'provider','id','thinking','sampling'}:
        raise ValueError('explicit host modelProfile required')
    for key,maximum in (('provider',128),('id',256)):
        value=model_profile[key]
        if (type(value)is not str or not value or len(value.encode('utf-8'))>maximum
                or any(c.isspace()or ord(c)<32 or 127<=ord(c)<=159 for c in value)):
            raise ValueError('invalid exact Pi model identity')
    if type(model_profile['thinking'])is not str or model_profile['thinking']not in _THINKING:
        raise ValueError('explicit Pi Thinking required')
    if type(model_profile['sampling'])is not str or model_profile['sampling']!='provider-default':
        raise ValueError('provider-default sampling required')
    values=tuple(model_profile[key]for key in ('provider','id','thinking','sampling'))
    if type(operation)is not str or operation not in ('retain','reflect'):
        raise ValueError('unexposed model profile operation')
    if operation=='reflect'and values!=('openai-codex','gpt-6-luna','max','provider-default'):
        raise ValueError('independent reflection profile is fixed')
    return _BoundModelProfile(values,assert_current,operation)


def capture_model_profile(binding):
    """Fresh owner check + detached snapshot; never infer a profile from a bank."""
    if type(binding)is not _BoundModelProfile:raise PermissionError('host modelProfile binding required')
    binding._assert_current()
    return dict(zip(('provider','id','thinking','sampling'),binding._values))


def _validate_route(arguments):
    for name,value in [('provider',PROVIDER),('model',MODEL),('base_url',BASE_URL),('api_key',PLACEHOLDER_KEY)]:
        if type(arguments.get(name))is not str or arguments[name]!=value:
            raise ValueError('unowned model/provider route')
    for name in ('extra_body','default_headers','litellmrouter_config','vertexai_credentials','codex_home','vertexai_project_id',
                 'modelProfile','model_profile','thinking','sampling','profile'):
        if arguments.get(name) is not None:
            raise ValueError('external provider/credential override disabled: '+name)
    # The pinned config passes its Vertex region default to every provider. It
    # is unused by this fixed internal route, not an alternate endpoint/auth.
    region=arguments.get('vertexai_region')
    if region is not None and (type(region)is not str or region!='us-central1'):
        raise ValueError('external provider region override disabled')


class ProviderBinding:
    def __init__(self,close_action,restore_action,close_admission=lambda:None):
        self._close_action,self._restore_action,self._close_admission=close_action,restore_action,close_admission
        self._close_task=None
    async def close(self):
        if self._close_task is None:
            self._close_admission()
            self._close_task=asyncio.create_task(self._close_action())
        cancelled=False
        while True:
            try:
                await asyncio.shield(self._close_task)
                break
            except asyncio.CancelledError:
                if self._close_task.cancelled():raise RuntimeError('provider cleanup cancellation is unknown')from None
                cancelled=True
        if cancelled:raise asyncio.CancelledError()
    def __call__(self):
        if self._close_task is None or not self._close_task.done()or self._close_task.cancelled()or self._close_task.exception()is not None:
            raise RuntimeError('owned provider cleanup must actually settle first')
        self._restore_action()


def bind_model_provider(wrapper_module,create_provider,assert_current):
    """The provided factory is an already captured FIRST-PARTY gateway port.

    Not renderer supplied code/config. Bind for the entire engine lifetime so a
    later bank override cannot instantiate an unowned provider or alternate key.
    Restore only after owned provider requests/cleanup have actually settled.
    """
    assert_current()
    from hindsight_api.engine import llm_wrapper
    if wrapper_module is not llm_wrapper or not callable(create_provider)or wrapper_module in _BINDINGS:
        raise ValueError('owned model constructor port required')
    original=wrapper_module.create_llm_provider;signature=inspect.signature(original)
    providers=[];accepting=True
    def factory(*args,**kwargs):
        assert_current()
        if not accepting or len(providers)>=32:raise RuntimeError('model construction admission closed/capacity')
        bound=signature.bind(*args,**kwargs);bound.apply_defaults();_validate_route(bound.arguments)
        provider=create_provider(**bound.arguments)
        providers.append(provider)
        return provider
    wrapper_module.create_llm_provider=factory;_BINDINGS[wrapper_module]=factory
    restored=False
    def restore():
        nonlocal restored
        if restored:return
        if wrapper_module.create_llm_provider is not factory or _BINDINGS.get(wrapper_module)is not factory:
            raise RuntimeError('model constructor ownership changed')
        # A provider's explicit lifecycle, not its ACK or an opaque JSON ID.
        if any(getattr(provider,'actual_pending',True)or not getattr(provider,'closed',False)for provider in providers):
            raise RuntimeError('model providers must actually close before releasing binding')
        wrapper_module.create_llm_provider=original;del _BINDINGS[wrapper_module];restored=True
    def close_admission():
        nonlocal accepting
        accepting=False
    async def close_providers():
        async def close_one(provider):await provider.cleanup()
        results=await asyncio.gather(*(close_one(provider)for provider in providers),return_exceptions=True)
        if any(isinstance(value,BaseException)for value in results)or any(getattr(provider,'actual_pending',True)or not getattr(provider,'closed',False)for provider in providers):
            raise RuntimeError('owned provider cleanup state unknown')
    return ProviderBinding(close_providers,restore,close_admission)


def unavailable_provider_factory(**kwargs):
    """Startup/read-only capability only: never fabricate an empty LLM result.

    Full extraction/reflection stays unavailable until a real owned gateway port
    is wired. This makes missing credentials/compatibility fail closed, not a mock
    replacement for Hindsight or an implicit local/chat/cloud fallback.
    """
    _validate_route(kwargs)
    from hindsight_api.engine.llm_interface import LLMInterface
    class UnavailableProvider(LLMInterface):
        actual_pending=False
        closed=False
        async def verify_connection(self):
            raise RuntimeError('model self-test/dispatch not authorized')
        async def call(self,*args,**kw):
            raise RuntimeError('Pion model gateway is unavailable')
        async def call_with_tools(self,*args,**kw):
            raise RuntimeError('Pion model gateway is unavailable')
        async def cleanup(self):
            self.closed=True
    return UnavailableProvider(**kwargs)
