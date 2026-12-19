# SPDX-License-Identifier: MIT
"""Bounded private operations on the ORIGINAL MemoryEngine, no HTTP/admin API.

Construction imports no vendor code or resources. The bootstrap supplies an
already owned engine and captured operation/source authority; command IDs/tags
are only correlations. Native facts are the only memory-content authority.
"""
import asyncio
import json
import math
import re
import uuid
from pion_memory import (NATIVE_AUTHORITY, record, identifier, fact_id, fingerprint,
                         text, utf16_length, assert_visible, fact_view, fact_summary, fact_etag, scope_tags,
                         source_document, source_operation, document_metadata)


RECALL_CONTEXT_BYTES = 24 * 1024
# The host adds these two ASCII IDs (at most 128 each) to every fact. Reserve
# their maximum serialized cost without sending application/renderer identity
# or credentials to Python. The extra comma joins an already nonempty fact.
_RECALL_IDENTITY_BYTES = len(json.dumps({'organizationId': 'x' * 128, 'botId': 'x' * 128},
                                      separators=(',', ':')).encode('utf8')) - 1


def _recall_context_bytes(facts):
    return (len(json.dumps(facts, ensure_ascii=False, separators=(',', ':'), allow_nan=False).encode('utf8'))
            + len(facts) * _RECALL_IDENTITY_BYTES)


def _record(value, required, optional=()):
    if type(value) is not dict or set(value)-set(required)-set(optional) or any(k not in value for k in required):
        raise ValueError('invalid private memory operation')
    return value


def _text(value, maximum, blank=False):
    if type(value) is not str or len(value)>maximum or (not blank and not value.strip()):
        raise ValueError('invalid private memory text')
    value.encode('utf-8',errors='strict')
    if '\x00' in value:raise ValueError('NUL in private memory text')
    return value


def _id(value):
    value=_text(value,128)
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._:-]*',value):raise ValueError('invalid private memory ID')
    return value


def _copy(value, maximum):
    nodes=0;used=0
    def check(item,depth):
        nonlocal nodes,used
        nodes+=1
        if nodes>32768:raise ValueError('private memory node budget')
        if type(item)is str:
            used+=len(item.encode('utf8',errors='strict'))
            if used>maximum:raise ValueError('private memory byte budget')
        if depth>32:raise ValueError('private memory depth')
        if item is None or type(item)in(bool,int,str):return
        if type(item)is float:
            if not math.isfinite(item):raise ValueError('nonfinite private value')
            return
        if type(item)is list:
            for v in item:check(v,depth+1)
            return
        if type(item)is dict:
            for k,v in item.items():
                if type(k)is not str:raise ValueError('private memory key')
                check(v,depth+1)
            return
        raise ValueError('private memory primitive JSON required')
    check(value,0)
    raw=json.dumps(value,ensure_ascii=False,separators=(',',':'),allow_nan=False).encode('utf8')
    if len(raw)>maximum:raise ValueError('private memory byte budget')
    return json.loads(raw)


class NativeMemoryOperations:
    def __init__(self,engine,assert_current,assert_scope,request_context,assert_chunks_mode,task_backend=None):
        self._engine=engine
        self._assert_current=assert_current
        self._assert_scope=assert_scope
        self._request_context=request_context
        self._assert_chunks_mode=assert_chunks_mode
        self._task_backend=task_backend
        self._active=None
        self._accepting=True
        self._unknown=False
        self._closing=None

    @property
    def actual_pending(self):return self._active is not None or self._unknown or self._closing is not None and not self._closing.done()
    @property
    def quarantined(self):return self._unknown

    async def execute(self,value):
        command=_copy(value,128*1024)
        self._assert_current()
        if not self._accepting or self._unknown or self._active is not None:raise RuntimeError('native memory admission busy/closed')
        self._assert_scope(command)  # captured host scope, NEVER a command nonce.
        task=asyncio.create_task(self._perform(command))
        self._active=task
        cancelled=False
        try:
            while True:
                try:result=await asyncio.shield(task);break
                except asyncio.CancelledError:
                    if task.cancelled():self._unknown=True;raise RuntimeError('native memory actual operation cancellation unknown')from None
                    cancelled=True
            if cancelled:raise asyncio.CancelledError()
            self._assert_current()
            return _copy(result,64*1024)
        finally:
            if task.done()and not task.cancelled():self._active=None

    async def _exists(self,bank):
        from hindsight_api.engine.memory_engine import fq_table
        backend=await self._engine._get_backend()
        async with backend.acquire()as conn:
            found=await conn.fetchrow(f'SELECT bank_id FROM {fq_table("banks")} WHERE bank_id = $1',bank)
        self._assert_current()
        return found is not None

    async def _get(self,bank,identifier,ctx):
        raw=await self._engine.get_memory_unit(bank,identifier,request_context=ctx)
        self._assert_current()
        if raw is not None and (fact_id(raw['id'])!=identifier or raw.get('state','valid')!='valid'):
            raise ValueError('native fact identity/state changed')
        return raw

    async def _document_facts(self,bank,document,ctx,c,byte_budget):
        page=await self._engine.list_memory_units(bank,document_id=document,limit=8,offset=0,
            tags=scope_tags(c),tags_match='any_strict',request_context=ctx)
        self._assert_current()
        if (type(page)is not dict or type(page.get('items'))is not list or len(page['items'])>8
                or type(page.get('total'))is not int or page['total']<len(page['items'])):
            raise ValueError('invalid native retained fact page')
        facts=[]
        for row in page['items']:
            if byte_budget<=0:break
            raw=await self._get(bank,fact_id(row['id']),ctx)
            if raw is None or raw.get('document_id')!=document:raise RuntimeError('native retained fact changed')
            assert_visible(raw,c)  # A size omission cannot conceal a foreign row.
            if utf16_length(raw.get('text')or'')>16384 or utf16_length(raw.get('context')or'')>4096:break
            view=fact_view(raw,c)
            if len(json.dumps(facts+[view],ensure_ascii=False).encode('utf8'))>byte_budget:break
            facts.append(view)
        # Storage completion and this bounded display page are separate. A
        # source may legitimately produce more than eight native facts; never
        # reject/reprocess it merely because the receipt cannot list all bodies.
        return {'facts':facts,'hasMore':len(facts)<page['total']}

    async def _retain(self,c,bank,ctx,documents):
        if self._task_backend is None:raise RuntimeError('captured native task backend unavailable')
        result=[]
        for document in documents:
            self._assert_current();self._assert_scope(c)
            metadata=document['metadata'];operation=metadata['pionOperationId'];doc=document['document_id']
            # Fresh status and full native payload/fingerprint checks. A prior
            # failed/pending/unknown submission is never submitted again.
            status=await source_operation(self._engine,bank,document)
            self._assert_current()
            previous=await self._engine.get_document(doc,bank,request_context=ctx)
            self._assert_current()
            if previous is not None:
                expected={'documentId':doc,'fingerprint':metadata['pionFingerprint'],
                          'operationId':operation,'source':metadata['pionSource']}
                if document_metadata(previous,c)!=expected or status is None:
                    raise ValueError('native source fingerprint/document conflict')
            if status is None:
                self._task_backend.arm(document,bank,ctx)
                try:
                    submitted=await self._engine.submit_async_retain(bank,[document],request_context=ctx,operation_id=operation)
                    self._assert_current()
                    if submitted.get('operation_id')!=operation:raise RuntimeError('native source submission changed')
                    status=await source_operation(self._engine,bank,document)
                    self._assert_current()
                except Exception:
                    # Earlier documents may already be committed; even the
                    # failing document may be partly written. No batch-atomic
                    # claim, compensating delete, status repair or resend.
                    result.append({'documentId':doc,'operationId':operation,'status':'unknown','facts':[]})
                    return {'documents':result,'complete':False}
                finally:self._task_backend.disarm()
            projection={'facts':[]}
            if status=='completed':
                remaining=max(0,36*1024-len(json.dumps(result,ensure_ascii=False).encode('utf8')))
                projection=await self._document_facts(bank,doc,ctx,c,remaining)
            result.append({'documentId':doc,'operationId':operation,'status':status,**projection})
            if status!='completed':return {'documents':result,'complete':False}
        return {'documents':result,'complete':True}

    async def _perform(self,c):
        action=c.get('action')
        self._assert_current();self._assert_scope(c)
        if action=='initialize':
            record(c,{'action','bankId'})
            identifier(c['bankId'])
            return {'initialized':True,'nativeAuthority':NATIVE_AUTHORITY}
        common={'action','bankId'};optional={'workspaceBindingId'}
        bank=identifier(c.get('bankId'));ctx=self._request_context([bank])
        scope_tags(c)
        if action=='list':
            record(c,common|{'limit'},optional|{'offset'})
            limit=c['limit'];offset=c.get('offset',0)
            if type(limit)is not int or not 1<=limit<=100 or type(offset)is not int or not 0<=offset<=1000000:raise ValueError('native fact page budget')
            if not await self._exists(bank):return {'items':[],'offset':offset,'hasMore':False}
            page=await self._engine.list_memory_units(bank,limit=limit,offset=offset,tags=scope_tags(c),tags_match='any_strict',request_context=ctx)
            self._assert_current()
            if type(page)is not dict or type(page.get('items'))is not list or len(page['items'])>limit or type(page.get('total'))is not int or page['total']<0:
                raise ValueError('invalid native fact page')
            items=[]
            for row in page['items']:
                summary=fact_summary(row,c)
                if len(json.dumps({'items':items+[summary]},ensure_ascii=False).encode('utf8'))>40*1024:break
                items.append(summary)
            return {'items':items,'offset':offset,'hasMore':offset+len(items)<page['total']}
        if action=='getDocumentMetadata':
            record(c,common|{'documentId'},optional)
            document=identifier(c['documentId'])
            raw=await self._engine.get_document(document,bank,request_context=ctx)
            self._assert_current()
            if raw is not None and raw.get('id')!=document:raise RuntimeError('native document identity changed')
            return document_metadata(raw,c)
        if action=='get':
            record(c,common|{'id'},optional)
            raw=await self._get(bank,fact_id(c['id']),ctx)
            return fact_view(raw,c)if raw is not None else None
        if action in('update','forget'):
            record(c,common|{'id','expectedEtag'}|({'content'}if action=='update'else set()),optional)
            target=fact_id(c['id']);expected=fingerprint(c['expectedEtag'])
            if action=='update':text(c['content'],16384)
            # The owned backend is reentrant for this same asyncio task. Hold
            # the actual native row lock through the fresh read, embedding and
            # the engine's nested savepoint write. No get->write race or custom
            # revision table; SQL/COMMIT/release uncertainty keeps its real slot.
            # The pinned generic fq_table deliberately refuses store-owned
            # memory_units. This one fixed lock targets the already-attested
            # PostgreSQL native schema, never a command-selected table/schema.
            backend=await self._engine._get_backend()
            self._assert_current()
            async with backend.acquire()as conn:
                async with conn.transaction():
                    locked=await conn.fetchrow('SELECT id FROM "pion_hindsight".memory_units WHERE bank_id = $1 AND id = $2 FOR UPDATE',bank,uuid.UUID(target))
                    self._assert_current()
                    if locked is None:raise ValueError('native fact edit conflict')
                    raw=await self._get(bank,target,ctx)
                    if raw is None or fact_etag(raw)!=expected:raise ValueError('native fact edit conflict')
                    before=fact_view(raw,c)
                    authorize=getattr(self._request_context,'authorize_fact',None)
                    if authorize is None:raise PermissionError('native fact writer unavailable')
                    authorize(raw)
                    self._assert_current();self._assert_scope(c)
                    if action=='update':
                        if raw.get('type',raw.get('fact_type'))not in('world','experience'):raise ValueError('derived native facts are not editable')
                        updated=await self._engine.update_memory_unit(bank,target,text=c['content'],request_context=ctx)
                        self._assert_current()
                        if updated is None:raise RuntimeError('native fact update unconfirmed')
                        result=fact_view(updated,c)
                        if (result['content']!=c['content'] or any(result.get(key)!=before.get(key)
                                for key in ('id','context','factType','tags','applicability','documentId','sources'))):
                            raise RuntimeError('native fact update mismatch')
                    else:
                        deleted=await self._engine.delete_memory_unit(target,bank_id=bank,request_context=ctx)
                        self._assert_current()
                        if deleted.get('success')is not True or deleted.get('unit_id')!=target:raise RuntimeError('native fact delete unconfirmed')
                        result={'id':target,'deleted':True}
            self._assert_current()
            return result
        if action in('remember','retain'):
            if action=='retain':
                record(c,common|{'documents','modelProfile'},optional)
                if type(c['documents'])is not list or not 1<=len(c['documents'])<=8:raise ValueError('native retain document budget')
                documents=[source_document(d,c,ordinary=True)for d in c['documents']]
            else:
                keys={'documentId','operationId','content','context','metadata','tags','fingerprint'}
                record(c,common|keys,optional)
                documents=[source_document({k:c[k]for k in keys},c,ordinary=False)]
                await self._assert_chunks_mode(bank,ctx)
                self._assert_current()
            if len({d['document_id']for d in documents})!=len(documents)or len({d['metadata']['pionOperationId']for d in documents})!=len(documents):raise ValueError('duplicate native source identity')
            return await self._retain(c,bank,ctx,documents)
        if action!='recall':raise ValueError('unexposed native operation')
        record(c,common|{'query','limit'},optional)
        query=text(c['query'],32768);limit=c['limit']
        if type(limit)is not int or not 1<=limit<=8:raise ValueError('native recall budget')
        if not await self._exists(bank):return {'facts':[]}
        result=await self._engine.recall_async(bank,query,max_tokens=8192,request_context=ctx,
            tags=scope_tags(c),tags_match='any_strict',include_entities=False,include_chunks=False,
            include_source_facts=False,enable_trace=False,_connection_budget=1)
        self._assert_current();self._assert_scope(c)
        facts=[];seen=set()
        # Inspect only the bounded ranked candidate window. A fact that cannot
        # fit is omitted whole; a later complete fact may still fit, with no
        # second recall, body truncation, retries or larger host budget.
        for index,candidate in enumerate(result.results):
            if index>=limit:break
            target_id=fact_id(str(candidate.id))
            if target_id in seen:continue
            seen.add(target_id)
            # Read the current FULL native fact, not a candidate document ID,
            # score, event date, reconstructed Core body or truncated snippet.
            raw=await self._get(bank,target_id,ctx)
            if raw is None:raise RuntimeError('native recall fact changed')
            view=fact_view(raw,c)
            if _recall_context_bytes(facts+[view])>RECALL_CONTEXT_BYTES:continue
            facts.append(view)
        return {'facts':facts}

    async def close(self):
        self._accepting=False
        if self._closing is None:
            async def joined():
                if self._active is not None:
                    try:await asyncio.shield(self._active)
                    except Exception:pass
                if self._unknown:raise RuntimeError('native memory actual state unknown')
                await self._engine.close()
            self._closing=asyncio.create_task(joined())
        cancelled=False
        while True:
            try:await asyncio.shield(self._closing);break
            except asyncio.CancelledError:
                if self._closing.cancelled():self._unknown=True;raise RuntimeError('native memory close unknown')from None
                cancelled=True
        if cancelled:raise asyncio.CancelledError()
