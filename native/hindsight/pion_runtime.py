# SPDX-License-Identifier: MIT
"""One owned MemoryEngine operation, not an HTTP/admin/background daemon.

The fixed entrypoint supplies verified paths and the captured private FD client.
A separate invocation never resumes a prior job. Native schema attestation precedes
engine startup; all provider/backend/executor state must actually close before its final
settlement marker. Constructors/import/status perform no vendor import or I/O.
"""
import asyncio
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from pion_service import NativeMemoryOperations, _copy, _record
from pion_migrations import IndexPolicy
from pion_memory import NATIVE_AUTHORITY, NATIVE_ANCHOR_DOCUMENT, identifier

# One empty native document holds schema/index provenance only, not fact bodies,
# versions, context uses, or a second memory ledger. It is never exposed as a
# source/fact, and no command can write this reserved document identifier.
_NATIVE_ANCHOR_DOCUMENT = NATIVE_ANCHOR_DOCUMENT


def _read_native_anchor(connection, bank, policy):
    from pion_migrations import SCHEMA, _validate_host_stamp
    rows = connection.exec_driver_sql(
        f'SELECT metadata::text, original_text, content_hash, to_json(tags)::text FROM '
        f'(SELECT retain_params->\'metadata\' AS metadata, original_text, content_hash, tags '
        f'FROM "{SCHEMA}".documents WHERE bank_id=$1 AND id=$2) AS native_anchor',
        (bank, _NATIVE_ANCHOR_DOCUMENT)).all()
    if len(rows) != 1:
        raise ValueError('missing native authority anchor; old/partial schema is not adopted')
    metadata, body, content_hash, tags = rows[0]
    if type(metadata) is not str or len(metadata.encode('utf8')) > 8192 or body is not None or content_hash is not None or tags != '[]':
        raise ValueError('invalid native authority anchor')
    anchor = _record(json.loads(metadata), {'nativeAuthority', 'bankId', 'stamp'})
    if anchor['nativeAuthority'] != NATIVE_AUTHORITY or anchor['bankId'] != bank:
        raise ValueError('native authority anchor identity mismatch')
    _validate_host_stamp(anchor['stamp'], policy)
    return _copy(anchor['stamp'], 8192)


def _create_native_anchor(connection, bank, policy, stamp, assert_current):
    from pion_migrations import SCHEMA, _validate_host_stamp
    _validate_host_stamp(stamp, policy)
    assert_current()
    # This is reached ONLY after this invocation's successful fresh migrations,
    # never after an existing schema read, missing anchor, or failed bootstrap.
    populated = connection.exec_driver_sql(
        f'SELECT EXISTS(SELECT 1 FROM "{SCHEMA}".banks UNION ALL SELECT 1 FROM "{SCHEMA}".documents '
        f'UNION ALL SELECT 1 FROM "{SCHEMA}".memory_units UNION ALL SELECT 1 FROM "{SCHEMA}".async_operations)').scalar_one()
    if populated:
        raise ValueError('native anchor creation requires this new empty schema')
    # The single captured Bot bank is prepared with the fresh schema. Global
    # exact/HNSW indexes were explicitly built by the owned migrations; later
    # retains must not auto-create banks and mutate the catalog being anchored.
    assert_current()
    connection.exec_driver_sql(f'INSERT INTO "{SCHEMA}".banks (bank_id) VALUES ($1)', (bank,))
    metadata = json.dumps({'nativeAuthority': NATIVE_AUTHORITY, 'bankId': bank, 'stamp': stamp}, separators=(',', ':'), allow_nan=False)
    assert_current()
    connection.exec_driver_sql(
        # The pinned native schema removed documents.metadata. Original
        # document metadata lives in retain_params.metadata, as get_document
        # itself reads it; no schema change or private provenance table.
        f'INSERT INTO "{SCHEMA}".documents (bank_id,id,retain_params,original_text,content_hash,tags) '
        f'VALUES ($1,$2,jsonb_build_object(\'metadata\',$3::jsonb),NULL,NULL,ARRAY[]::varchar[])',
        (bank, _NATIVE_ANCHOR_DOCUMENT, metadata))
    actual = _read_native_anchor(connection, bank, policy)
    if actual != stamp:
        raise ValueError('native authority anchor write mismatch')
    return actual


def _load_or_create_native_stamp(request, migration_root, policy, supplied_stamp, command, assert_current):
    """Reopen only from the real Native metadata anchor, never Core or JSON IDs.

    The anchor is integrity/provenance within the captured private database, not
    authentication: host release verification, FD owner and source gates remain
    mandatory. No repair, reanchor, migration retry, or adoption of existing data.
    """
    from pion_dbapi import Connection, create_owned_engine
    from pion_migrations import SCHEMA, run_owned_migrations, _validate_host_stamp
    bank = identifier(command.get('bankId'))
    if command.get('action') == 'initialize':
        _record(command, {'action', 'bankId'})
    if supplied_stamp is not None:
        _validate_host_stamp(supplied_stamp, policy)

    def database(work):
        assert_current()
        db = Connection(request, assert_current).open(); engine = None
        try:
            engine = create_owned_engine(db)
            with engine.connect() as connection:
                result = work(connection)
                connection.commit(); assert_current()
                return result
        finally:
            try: db.close()
            finally:
                if engine is not None and not db.unknown: engine.dispose()

    def inspect(connection):
        connection.exec_driver_sql('SET TRANSACTION READ ONLY')
        exists = connection.exec_driver_sql('SELECT EXISTS(SELECT 1 FROM pg_namespace WHERE nspname=$1)', (SCHEMA,)).scalar_one()
        if not exists:
            if supplied_stamp is not None or command.get('action') != 'initialize':
                raise ValueError('native schema is not initialized')
            return None
        return _read_native_anchor(connection, bank, policy)

    stamp = database(inspect)
    if stamp is None:
        # Absence, not an exception/missing marker, is the only create branch.
        stamp = run_owned_migrations(request, migration_root, policy, assert_current, assert_current)
        created = stamp
        stamp = database(lambda connection: _create_native_anchor(connection, bank, policy, created, assert_current))
    if supplied_stamp is not None and stamp != supplied_stamp:
        raise ValueError('native authority anchor changed')
    assert_current()
    return stamp


def _join_temporal_executor():
    """Join the fixed upstream recall CPU pool, not its wait=False atexit hook.

    Single owned process/operation, no plugins or background producers. Read only
    the already loaded pinned module: importing a new module during close is not
    permitted. Module/ID identity here is lifecycle bookkeeping, not authority.
    """
    module=sys.modules.get('hindsight_api.engine.search.temporal_extraction')
    if module is None:return
    with module._executor_lock:
        executor=module._executor
        if executor is None:return
        if type(executor)is not ThreadPoolExecutor:raise RuntimeError('unexpected recall CPU executor')
        executor.shutdown(wait=True,cancel_futures=False)
        if any(thread.is_alive()for thread in executor._threads)or module._executor is not executor:
            raise RuntimeError('recall CPU threads not joined')
        module._executor=None


def bind_retain_no_resend(extraction, assert_current, actually_closed):
    """Bypass the pinned output-overflow recursive retry, not initial chunking.

    Zero provider retries alone does not remove native shape-repair re-asks or
    OutputTooLongError's recursive half-chunk calls. Each original chunk gets
    exactly one native extraction attempt; partial/failure is never repaired.
    This private process-wide binding is restored only after actual closure.
    """
    assert_current()
    original = extraction._extract_facts_with_auto_split
    single = extraction._extract_facts_from_chunk
    async def once(chunk, chunk_index, total_chunks, event_date, context, llm_config, config,
                   agent_name=None, metadata=None, attachment_loader=None, vlm_config=None, extraction_prompt=None):
        assert_current()
        for key in ('llm_max_retries', 'retain_llm_max_retries'):
            if type(getattr(config, key, None)) is not int or getattr(config, key) != 0:
                raise PermissionError('native extraction retry/repair disabled')
        result = await single(chunk=chunk, chunk_index=chunk_index, total_chunks=total_chunks,
            event_date=event_date, context=context, llm_config=llm_config, config=config,
            agent_name=agent_name, metadata=metadata, attachment_loader=attachment_loader,
            vlm_config=vlm_config, extraction_prompt=extraction_prompt)
        assert_current()
        return result
    extraction._extract_facts_with_auto_split = once
    restored = False
    def restore():
        nonlocal restored
        if restored:return
        actually_closed()
        if extraction._extract_facts_with_auto_split is not once or extraction._extract_facts_from_chunk is not single:
            raise RuntimeError('native extraction binding changed')
        extraction._extract_facts_with_auto_split = original
        restored = True
    return restore


def create_captured_task_backend(base, runtime):
    """Only await this submit's single inline task; never execute_task/poll/retry."""
    class CapturedTasks(base):
        def __init__(self):
            super().__init__();self._armed=None;self._used=False;self._active=None
        async def initialize(self):self._initialized=True
        def arm(self,document,bank,context):
            runtime._assert_current()
            if self._armed is not None or self._active is not None or not self._initialized:
                raise RuntimeError('native task backend busy/closed')
            self._armed=(document,bank,context);self._used=False
        def disarm(self):
            if self._active is not None:raise RuntimeError('native inline retain task not joined')
            self._armed=None
        async def submit_task(self,task):
            runtime._assert_current()
            if self._armed is None or self._used or not self._initialized:
                raise PermissionError('no implicit Native background work')
            self._used=True;self._active=asyncio.current_task()
            try:
                from pion_memory import run_captured_retain_task
                document,bank,context=self._armed
                await run_captured_retain_task(runtime._engine,task,document,bank,context,runtime._assert_current)
            finally:self._active=None
        async def shutdown(self):
            if self._armed is not None or self._active is not None:raise RuntimeError('native inline retain task not joined')
            self._initialized=False
    return CapturedTasks()


class PionNativeRuntime:
    def __init__(self,rpc,migration_root,configuration,assert_current):
        self._rpc=rpc;self._migration_root=migration_root;self._config=_copy(configuration,128*1024)
        self._assert_current=assert_current;self._executor=None;self._engine=None;self._backend=None
        self._restore_backend=None;self._model_binding=None;self._index_binding=None;self._retain_binding=None
        self._operation=None;self._attempted=False;self._executed=False;self._unknown=False;self._closing=None
        self.stamp=None
    @property
    def actual_pending(self):
        return self._unknown or self._executor is not None or self._backend is not None and self._backend.actual_pending or self._operation is not None and self._operation.actual_pending
    @property
    def quarantined(self):return self._unknown
    async def open(self):
        self._assert_current()
        if self._attempted or self._closing is not None:raise RuntimeError('native runtime starts exactly once')
        self._attempted=True
        c=_record(self._config,{'nativeAuthority','index','stamp','embedding','command'})
        # A caller-provided string requests this protocol; it cannot attest that
        # an old bundle implements it. The actual implementation constant is
        # separately returned on the captured FD before any model dispatch.
        if c['nativeAuthority']!=NATIVE_AUTHORITY:raise PermissionError('unsupported native authority')
        index=_record(c['index'],{'binding','dimensions','search'})
        self._policy=IndexPolicy(index['binding'],index['dimensions'],index['search'])
        # NO vendor Alembic env.py, discovery, alternate connection or migration retry.
        from pion_migrations import attest_owned_schema
        self._executor=ThreadPoolExecutor(max_workers=1,thread_name_prefix='pion-native-schema')
        asyncio.get_running_loop().set_default_executor(self._executor)
        def migration():
            self._assert_current()
            stamp=_load_or_create_native_stamp(self._rpc.request_from_owned_thread,self._migration_root,self._policy,c['stamp'],c['command'],self._assert_current)
            from pion_dbapi import Connection
            reset=Connection(self._rpc.request_from_owned_thread,self._assert_current).open()
            try:reset.cursor().execute('SET search_path TO public');reset.commit()
            finally:reset.close()
            def stamp_authorized(actual):
                if actual!=stamp:raise PermissionError('native stamp changed')
            return attest_owned_schema(self._rpc.request_from_owned_thread,self._migration_root,self._policy,stamp,self._assert_current,stamp_authorized)
        task=asyncio.get_running_loop().run_in_executor(self._executor,migration)
        cancelled=False
        while True:
            try:self.stamp=await asyncio.shield(task);break
            except asyncio.CancelledError:
                if task.cancelled():self._unknown=True;raise RuntimeError('schema thread actual state unknown')from None
                cancelled=True
        if cancelled:raise asyncio.CancelledError()
        self._assert_current()
        # The Node receiver compares this ACTUAL captured schema/index stamp
        # with its captured runtime authority; never with a Core memory ledger.
        await self._rpc.request('runtime.attest',{'stamp':self.stamp,'nativeAuthority':NATIVE_AUTHORITY})
        self._assert_current()
        from hindsight_api.config import get_config,_get_raw_config
        config=get_config()
        raw_config=_get_raw_config()
        for prefix in('','retain_','reflect_','consolidation_','mental_model_refresh_'):
            if getattr(raw_config,prefix+'llm_members',None):raise PermissionError('unapproved native multi-model route')
        required={'database_schema':'pion_hindsight','vector_extension':'pgvector','text_search_extension':'native','llm_reasoning_effort':'max'}
        for key,value in required.items():
            if getattr(config,key,None)!=value:raise ValueError('uncontrolled native runtime configuration: '+key)
        from hindsight_api.engine import memory_engine,llm_wrapper
        from hindsight_api.engine.cross_encoder import RRFPassthroughCrossEncoder
        from hindsight_api.engine.embeddings import OpenAIEmbeddings
        from hindsight_api.engine.task_backend import TaskBackend
        from hindsight_api.engine.retain import bank_utils
        from pion_scope import bind_operation_scope
        validator,request_context=bind_operation_scope(c['command'],self._assert_current)
        from pion_engine_backend import create_engine_backend,bind_single_backend
        from pion_index_policy import bind_bank_index_policy
        from pion_model_provider import bind_model_provider,bind_model_profile,PROVIDER,MODEL,BASE_URL,PLACEHOLDER_KEY
        from pion_gateway_provider import gateway_provider_factory
        runtime=self
        tasks=create_captured_task_backend(TaskBackend,self)
        e=_record(c['embedding'],{'model','baseUrl','dimensions','queryPrefix','passagePrefix','reranker'})
        if e['dimensions']!=self._policy.dimensions or e['reranker']!='rrf-only':raise ValueError('native model/index binding mismatch')
        # The host has already attested the saved fixed-loopback configuration;
        # Python nevertheless rejects alternate endpoints before creating a client.
        from urllib.parse import urlsplit
        endpoint=urlsplit(e['baseUrl'])
        if endpoint.scheme!='http'or endpoint.hostname!='127.0.0.1'or endpoint.path!='/v1'or endpoint.query or endpoint.fragment or endpoint.username or endpoint.password or not endpoint.port:
            raise ValueError('fixed loopback embedding route required')
        class OwnedOpenAIEmbeddings(OpenAIEmbeddings):
            async def _embed_batch(self,batch):
                runtime._assert_current()
                await runtime._rpc.request('embedding.permit',{'model':self.model,'baseUrl':self.base_url,'dimensions':self.dimensions,'input':batch})
                runtime._assert_current()
                # Original upstream transport/batching/codec; no Pion embed API,
                # clipping, projection, normalization, repair or alternate model.
                return await super()._embed_batch(batch)
        self._backend=create_engine_backend(self._rpc.request,self._assert_current,memory_engine.MemoryEngine)
        self._restore_backend=bind_single_backend(memory_engine,self._backend,self._assert_current)
        model_profile=None
        if c['command'].get('action')=='retain':
            model_profile=_record(c['command'].get('modelProfile'),{'provider','id','thinking','sampling'})
            from pion_service import _id,_text
            _id(model_profile['provider']);_text(model_profile['id'],256)
            if model_profile['thinking']not in('off','minimal','low','medium','high','xhigh','max')or model_profile['sampling']!='provider-default':
                raise ValueError('captured retain model profile required')
        def assert_model(payload):
            self._assert_current()
            if c['command'].get('action')!='retain' or model_profile is None:raise PermissionError('operation never authorized a generative model')
        provider_options={'count_only_accepted':True}
        if model_profile is not None:
            provider_options['model_profile']=bind_model_profile(model_profile,self._assert_current,operation='retain')
        gateway=gateway_provider_factory(self._rpc.request,self._assert_current,assert_model,**provider_options)
        def captured_provider(**kwargs):
            self._assert_current()
            if model_profile is not None:
                # The upstream global config still has the fixed internal max
                # sentinel. Only this first-party construction adapter applies
                # the captured Pi Thinking, never a model/bank-provided profile.
                if kwargs.get('reasoning_effort')!='max':raise PermissionError('uncaptured native model effort override')
                kwargs={**kwargs,'reasoning_effort':model_profile['thinking']}
            return gateway(**kwargs)
        self._model_binding=bind_model_provider(llm_wrapper,captured_provider,self._assert_current)
        def actually_closed():
            if self._backend.actual_pending or self._backend.is_ready:raise RuntimeError('backend still physically pending')
        self._index_binding=bind_bank_index_policy(bank_utils,self._policy,self._assert_current,actually_closed)
        from hindsight_api.engine.retain import fact_extraction
        self._retain_binding=bind_retain_no_resend(fact_extraction,self._assert_current,actually_closed)
        self._engine=memory_engine.MemoryEngine(db_url='pion://memory',memory_llm_provider=PROVIDER,memory_llm_api_key=PLACEHOLDER_KEY,
            memory_llm_base_url=BASE_URL,memory_llm_model=MODEL,
            embeddings=OwnedOpenAIEmbeddings(api_key='pion-local-embedding-placeholder',model=e['model'],base_url=e['baseUrl'],dimensions=e['dimensions'],
                max_retries=0,query_prefix=e['queryPrefix'],passage_prefix=e['passagePrefix']),cross_encoder=RRFPassthroughCrossEncoder(),
            pool_min_size=1,pool_max_size=1,db_command_timeout=0,db_acquire_timeout=0,task_backend=tasks,operation_validator=validator,run_migrations=False,skip_llm_verification=True)
        await self._engine.initialize();self._assert_current()
        if self._engine._maintenance_loop._task is not None:raise RuntimeError('unowned maintenance producer')
        # Per-process, captured operation policy: use the original chunks
        # algorithm for authored facts, normal native extraction for retain.
        # Do not rewrite bank configuration or permit user retain strategies to
        # redirect models, enable consolidation, or re-extract authored text.
        from dataclasses import replace
        resolve=self._engine._config_resolver.resolve_full_config
        async def resolve_captured(bank,ctx=None,*,cached=True):
            resolved=await resolve(bank,ctx,cached=cached)
            self._assert_current()
            if resolved.enable_auto_consolidation:raise PermissionError('unapproved bank background policy')
            if getattr(resolved,'llm_members',None)or getattr(resolved,'retain_llm_members',None):raise PermissionError('unapproved native multi-model route')
            if c['command'].get('action')in('remember','retain'):
                resolved=replace(resolved,retain_extraction_mode='chunks'if c['command']['action']=='remember'else'concise',
                    retain_default_strategy=None,retain_strategies={},llm_temperature_retain=None,
                    llm_max_retries=0,retain_llm_max_retries=0)
            return resolved
        self._engine._config_resolver.resolve_full_config=resolve_captured
        async def chunks(bank,ctx):
            resolved=await resolve_captured(bank,ctx)
            self._assert_current()
            if resolved.retain_extraction_mode!='chunks'or resolved.enable_auto_consolidation:raise PermissionError('unapproved bank retain policy')
        def scope(command):
            if command!=c['command']:raise PermissionError('native command escaped captured operation')
        self._operation=NativeMemoryOperations(self._engine,self._assert_current,scope,request_context,chunks,tasks)
    async def execute(self):
        self._assert_current()
        if self._operation is None or self._closing is not None:raise RuntimeError('native engine not ready')
        if self._executed:raise RuntimeError('native runtime executes its captured operation exactly once')
        self._executed=True
        command=self._config['command'];action=command.get('action')
        if action=='initialize':return await self._operation.execute(command)
        # Hierarchical fields MUST use the actual bank resolver, not get_config's
        # static proxy (which intentionally refuses bank-configurable fields).
        from hindsight_api.models import RequestContext
        banks=[command['bankId']]
        for bank in banks:
            resolved=await self._engine._config_resolver.resolve_full_config(bank,RequestContext(allowed_bank_ids=[bank]))
            self._assert_current()
            if resolved.enable_auto_consolidation:raise PermissionError('unapproved bank background policy')
            if action=='retain'and resolved.retain_extraction_mode=='chunks':raise PermissionError('retain must use native fact extraction')
        return await self._operation.execute(command)
    async def close(self):
        if self._closing is None:
            async def joined():
                failures=[]
                try:
                    if self._operation is not None:await self._operation.close()
                    elif self._engine is not None:await self._engine.close()
                    elif self._backend is not None:await self._backend.shutdown()
                except BaseException as error:failures.append(error)
                try:
                    if self._model_binding is not None:await self._model_binding.close()
                except BaseException as error:failures.append(error)
                try:_join_temporal_executor()
                except BaseException as error:failures.append(error)
                for restore in (self._retain_binding,self._index_binding.restore if self._index_binding is not None else None,self._restore_backend,self._model_binding):
                    if restore is not None:
                        try:restore()
                        except BaseException as error:failures.append(error)
                if self._executor is not None:
                    executor=self._executor;executor.shutdown(wait=True,cancel_futures=False)
                    if any(t.is_alive()for t in executor._threads):raise RuntimeError('schema threads not joined')
                    self._executor=None
                if failures:self._unknown=True;raise RuntimeError('native cleanup actual state unknown')from None
            self._closing=asyncio.create_task(joined())
        cancelled=False
        while True:
            try:await asyncio.shield(self._closing);break
            except asyncio.CancelledError:
                if self._closing.cancelled():self._unknown=True;raise RuntimeError('native close actual state unknown')from None
                cancelled=True
        if cancelled:raise asyncio.CancelledError()
