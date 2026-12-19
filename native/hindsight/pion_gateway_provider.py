# SPDX-License-Identifier: MIT
"""Hindsight LLMInterface -> captured Pion SDK RPC. No HTTP/auth/provider fallback.

Factory import is explicit; module import is stdlib-only and opens no resource.
The RPC receiver MUST bind the real source/operation, approve actual input/schema
and durably reserve its operation's <=4 calls before a one-call SDK worker starts.
"""
import asyncio
import json
from contextlib import asynccontextmanager
from pion_model_provider import _validate_route, capture_model_profile
from pion_service import _copy, _text, _record


@asynccontextmanager
async def _no_permit():yield


def _messages(messages):
    if type(messages)is not list or not 1<=len(messages)<=64:raise ValueError('model message budget')
    system=[];turns=[];pending={}
    for msg in messages:
        if type(msg)is not dict:raise ValueError('model message object')
        role=msg.get('role')
        content=msg.get('content')
        if role=='system':
            if turns:raise ValueError('mid-conversation system override unsupported')
            _record(msg,{'role','content'});system.append(_text(content,32*1024));continue
        if role=='user':
            _record(msg,{'role','content'});turns.append({'role':'user','text':_text(content,128*1024,True)});continue
        if role=='assistant':
            _record(msg,{'role','content'}, {'tool_calls'})
            calls=[]
            for call in msg.get('tool_calls')or[]:
                _record(call,{'id','type','function'})
                if call['type']!='function':raise ValueError('unexposed native tool type')
                fn=_record(call['function'],{'name','arguments'})
                args=json.loads(fn['arguments'])if type(fn['arguments'])is str else fn['arguments']
                if type(args)is not dict:raise ValueError('tool argument object required')
                identifier=_text(call['id'],256);name=_text(fn['name'],64)
                if identifier in pending:raise ValueError('tool call replay')
                pending[identifier]=name;calls.append({'id':identifier,'name':name,'arguments':args})
            turns.append({'role':'assistant','text':''if content is None else _text(content,128*1024,True),'toolCalls':calls});continue
        if role=='tool':
            _record(msg,{'role','content','tool_call_id'}, {'name'})
            identifier=_text(msg['tool_call_id'],256);name=pending.pop(identifier,None)
            if name is None or msg.get('name',name)!=name:raise ValueError('tool result source mismatch')
            turns.append({'role':'tool','text':_text(content,128*1024,True),'toolCallId':identifier,'toolName':name,'isError':False});continue
        raise ValueError('unexposed model message role')
    if pending or not system or not turns:raise ValueError('incomplete model transcript')
    return '\n\n'.join(system),turns


def _meter(result,*,partial=False):
    """NON-authoritative native projection. Node alone records real SDK usage.

    Pi output includes reasoning; native output explicitly excludes it. Unknown
    reasoning therefore makes visible output/total unknown, not zero thoughts.
    Pi input excludes cache reads/writes; missing cache splits likewise make the
    native inclusive input unknown. There is no native cache-write fee field.
    """
    usage=result.get('usage')
    if type(usage)is not dict:raise RuntimeError('provider usage is unknown, not zero/free')
    required={'inputTokens','outputTokens'}
    optional={'cacheReadTokens','cacheWriteTokens','reasoningTokens'}
    if not partial:required|=optional;optional=set()
    _record(usage,required,optional)
    if any(type(v)is not int or not 0<=v<=2**53-1 for v in usage.values()):raise RuntimeError('invalid provider token semantics')
    reasoning=usage.get('reasoningTokens')
    if reasoning is not None and reasoning>usage['outputTokens']:raise RuntimeError('unsupported provider token accounting')
    if not partial and usage['cacheWriteTokens']!=0:raise RuntimeError('independent reflection token accounting unchanged')
    i=sum(usage[k]for k in ('inputTokens','cacheReadTokens','cacheWriteTokens'))if 'cacheReadTokens'in usage and 'cacheWriteTokens'in usage else None
    o=usage['outputTokens']-reasoning if reasoning is not None else None
    total=i+o if i is not None and o is not None else None
    if any(v is not None and v>2**53-1 for v in (i,o,total)):raise RuntimeError('native usage projection overflow')
    return {'input_tokens':i,'output_tokens':o,'cached_tokens':usage.get('cacheReadTokens'),'thoughts_tokens':reasoning,'total_tokens':total}


def gateway_provider_factory(rpc,assert_current,assert_model_operation,*,model_profile=None,count_only_accepted=False):
    """Captured first-party callbacks, not renderer functions or JSON approval.

    model_profile is bind_model_profile(command['modelProfile'], assert_current,
    operation='retain'|'reflect'), once per owned runtime. Absent permits ONLY
    construction/read-only startup; any model call refuses before RPC. Ordinary
    retain is pi-configured/provider-default, never a pre-extracted MemoryDraft.
    assert_model_operation must still approve/digest the WHOLE input+tool schema
    and Node must reject unsupported transports before authentication/dispatch.
    """
    profile=capture_model_profile(model_profile)if model_profile is not None else None
    retain=profile is not None and model_profile.operation=='retain'
    from hindsight_api.engine.llm_interface import LLMInterface, LLM_TOOL_CHOICE_AUTO
    from hindsight_api.engine.response_models import LLMCallResult,LLMToolCallResult,LLMToolCall,TokenUsage
    from pydantic import BaseModel

    # Pinned TokenUsage cannot express missing splits. Extend ONLY the private
    # retain provider's projection, preserving unknown through upstream sums.
    # No model_construct/schema bypass, fake zero, second charge or vendor patch.
    class NativeUsageProjection(TokenUsage):
        input_tokens:int|None=None
        output_tokens:int|None=None
        total_tokens:int|None=None
        cached_tokens:int|None=None
        thoughts_tokens:int|None=None
        def __add__(self,other):
            if not isinstance(other,TokenUsage):return NotImplemented
            return NativeUsageProjection(**{k:None if getattr(self,k)is None or getattr(other,k)is None else getattr(self,k)+getattr(other,k)
                for k in ('input_tokens','output_tokens','total_tokens','cached_tokens','thoughts_tokens')})
        def __radd__(self,other):return self.__add__(other)
    class NativeCallProjection(LLMCallResult):
        usage:NativeUsageProjection
    if retain:
        # Fail a changed/incompatible result schema BEFORE any model consumption,
        # including the real upstream zero-initialized aggregation direction.
        try:
            probe=NativeUsageProjection(input_tokens=1,output_tokens=None,total_tokens=None,cached_tokens=None,thoughts_tokens=None)
            initial=TokenUsage(input_tokens=0,output_tokens=0,total_tokens=0,cached_tokens=0,thoughts_tokens=0)
            combined=initial+probe
            projected=NativeCallProjection(content=None,usage=combined)
            if (projected.usage.input_tokens!=1 or projected.usage.output_tokens is not None or projected.usage.total_tokens is not None
                    or projected.usage.cached_tokens is not None or projected.usage.thoughts_tokens is not None):raise ValueError('native usage loses unknown')
        except Exception:raise RuntimeError('native nullable usage projection unsupported; no model dispatched')from None

    class GatewayProvider(LLMInterface):
        def __init__(self,**kwargs):
            _validate_route(kwargs)
            effort=profile['thinking']if profile is not None else 'max'
            if type(kwargs.get('reasoning_effort'))is not str or kwargs['reasoning_effort']!=effort:
                raise ValueError('native effort differs from captured host profile')
            super().__init__(**kwargs)
            self._tasks=set();self._accepting=True;self.closed=False;self._closing=None;self._unknown=False
        @property
        def actual_pending(self):return bool(self._tasks)or self._unknown or self._closing is not None and not self._closing.done()
        async def verify_connection(self):raise PermissionError('no model startup/self-test permission')
        async def _invoke(self,messages,tools,choice,scope,max_completion_tokens,temperature,attempt_context):
            assert_current()
            if profile is None:raise PermissionError('explicit host modelProfile binding required before generation')
            if capture_model_profile(model_profile)!=profile:raise PermissionError('captured modelProfile changed')
            if not self._accepting or self._unknown or len(self._tasks)>=4:raise RuntimeError('Pion model operation capacity/closed')
            if max_completion_tokens is not None:
                if type(max_completion_tokens)is not int or max_completion_tokens<=0 or not count_only_accepted:
                    raise PermissionError('SDK output cap unsupported without explicit host count-only admission')
            system,turns=_messages(messages)
            request={'version':1,'provider':profile['provider'],'model':profile['id'],'thinking':profile['thinking'],
                     'profile':'pi-configured'if retain else 'builtin-oauth','budget':'request-count-only',
                     'system':system,'messages':turns,'tools':tools,'toolChoice':choice}
            if temperature is not None:
                if retain:raise PermissionError('retain requires provider-default sampling; no parameter repair/resend')
                if type(temperature)not in(int,float)or not 0<=temperature<=2:raise ValueError('invalid temperature')
                request['temperature']=temperature
            payload=_copy({'input':request,'nativeScope':_text(scope,64),'requestedMaxOutputTokens':max_completion_tokens},128*1024)
            assert_model_operation(payload)  # recall/erase MUST reject before RPC.
            assert_current()
            async def one():
                async with attempt_context()if attempt_context is not None else _no_permit():
                    assert_current()
                    if not self._accepting:raise RuntimeError('model admission closed before dispatch')
                    if capture_model_profile(model_profile)!=profile:raise PermissionError('captured modelProfile changed')
                    return await rpc('model.call',payload)  # ONE request; no repair/backoff/retry.
            task=asyncio.create_task(one());self._tasks.add(task);cancelled=False
            try:
                while True:
                    try:result=await asyncio.shield(task);break
                    except asyncio.CancelledError:
                        if task.cancelled():self._unknown=True;raise RuntimeError('actual model RPC state unknown')from None
                        cancelled=True
                if cancelled:raise asyncio.CancelledError()
                assert_current()
                if capture_model_profile(model_profile)!=profile:raise PermissionError('captured modelProfile changed')
                result=_copy(result,128*1024)
                if (type(result)is not dict or not result.get('dispatched')or not result.get('sdkSettled')or not result.get('transportComplete')
                        or result.get('outputWithheld')or result.get('stopReason')not in('stop','toolUse')):
                    raise RuntimeError('Pion model result unavailable; no automatic resend')
                return result
            finally:
                if task.done()and not task.cancelled():self._tasks.discard(task)
        async def call(self,messages,response_format=None,max_completion_tokens=None,temperature=None,scope='memory',max_retries=10,
                       initial_backoff=1.0,max_backoff=60.0,skip_validation=False,strict_schema=False,cached_prefix=None,attempt_context=None):
            if cached_prefix is not None:raise ValueError('foreign provider cache handle unsupported')
            # Native retry arguments never create a retry loop in this provider.
            tools=[];choice='none'
            if response_format is not None:
                if not isinstance(response_format,type)or not issubclass(response_format,BaseModel):raise ValueError('native response schema class required')
                tools=[{'name':'pion_result','description':'Return the exact requested structured result.','parameters':response_format.model_json_schema()}];choice='required'
            result=await self._invoke(messages,tools,choice,scope,max_completion_tokens,temperature,attempt_context)
            usage=_meter(result,partial=retain)
            if response_format is None:content=_text(result['text'],64*1024,True)
            else:
                calls=result.get('toolCalls')
                if type(calls)is not list or len(calls)!=1 or calls[0].get('name')!='pion_result':raise RuntimeError('strict structured model output missing')
                args=calls[0]['arguments']
                content=args if skip_validation else response_format.model_validate_json(json.dumps(args,allow_nan=False),strict=True)
            if retain:return NativeCallProjection(content=content,usage=NativeUsageProjection(**usage))
            return LLMCallResult(content=content,usage=TokenUsage(**usage))
        async def call_with_tools(self,messages,tools,max_completion_tokens=None,temperature=None,scope='tools',max_retries=5,
                                  initial_backoff=1.0,max_backoff=30.0,tool_choice=LLM_TOOL_CHOICE_AUTO,cached_prefix=None,
                                  cached_prefix_message_count=0,attempt_context=None):
            # Retain extraction uses call(response_format=...), not the native
            # reflect tool loop, whose direct scalar += cannot preserve unknown
            # usage. Refuse that unsupported path BEFORE consuming a model.
            if retain:raise PermissionError('retain native tool-loop usage is not nullable; no model dispatched')
            if cached_prefix is not None or cached_prefix_message_count:raise ValueError('foreign provider cache handle unsupported')
            if type(tools)is not list or len(tools)>16:raise ValueError('native tool budget')
            projected=[]
            for tool in tools:
                _record(tool,{'type','function'})
                if tool['type']!='function':raise ValueError('unexposed tool type')
                f=_record(tool['function'],{'name','description','parameters'},{'strict'})
                projected.append({'name':_text(f['name'],64),'description':_text(f['description'],8192),'parameters':f['parameters']})
            choice=tool_choice.mode.value
            if choice=='named':
                projected=[tool for tool in projected if tool['name']==tool_choice.selected_function_name]
                if len(projected)!=1:raise ValueError('unknown named tool')
                choice='required'
            if choice not in('auto','none','required'):raise ValueError('unknown tool selection')
            result=await self._invoke(messages,projected,choice,scope,max_completion_tokens,temperature,attempt_context)
            usage=_meter(result,partial=retain);usage.pop('total_tokens')
            return LLMToolCallResult(content=result['text']or None,tool_calls=[LLMToolCall.model_validate(call,strict=True)for call in result['toolCalls']],
                finish_reason='tool_calls'if result['stopReason']=='toolUse'else 'stop',**usage)
        async def cleanup(self):
            self._accepting=False
            if self._closing is None:
                async def join():
                    pending=list(self._tasks)
                    if pending:await asyncio.gather(*(asyncio.shield(t)for t in pending),return_exceptions=True)
                    if self._unknown:raise RuntimeError('model provider actual state unknown')
                    self.closed=True
                self._closing=asyncio.create_task(join())
            cancelled=False
            while True:
                try:await asyncio.shield(self._closing);break
                except asyncio.CancelledError:
                    if self._closing.cancelled():self._unknown=True;raise RuntimeError('model cleanup state unknown')from None
                    cancelled=True
            if cancelled:raise asyncio.CancelledError()
    def factory(**kwargs):
        assert_current();return GatewayProvider(**kwargs)
    return factory
