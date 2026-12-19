# SPDX-License-Identifier: MIT
"""Explicit owned execution of the pinned 111-revision Alembic tree.

No upstream env.py/migrations.py entrypoint, URL, driver, dotenv, plugin/version
locations, process pool, retry, repair or fake stamp. Invoke only on a joined
bootstrap-owned thread with a captured SQL RPC and a live create-index receipt.
"""
from dataclasses import dataclass
from pathlib import Path
import hashlib
import json
import os
import re
import stat
from pion_dbapi import Connection, create_owned_engine

SCHEMA = 'pion_hindsight'
SOURCE_COMMIT = '39c65ffe2f140d0c84cee58566cad8900c5b9908'
MIGRATION_TREE_SHA256 = '5af00f4a8eae475b5a16a31a8eebc216df07ccea0b83c6cbb18a04bfec49a46e'
EXPECTED_HEAD = 'c8e2f4a6b1d3'


@dataclass(frozen=True)
class IndexPolicy:
    model_binding: str
    dimensions: int
    search: str
    def __post_init__(self):
        if type(self.model_binding) is not str or not re.fullmatch(r'[0-9a-f]{64}',self.model_binding):
            raise ValueError('index configuration/sample binding required, not weight authentication')
        if (type(self.dimensions) is not int or (self.dimensions,self.search) not in ((4096,'exact'),(1024,'hnsw'))):
            raise ValueError('unsupported native index policy; no projection or implicit fallback')
    def snapshot(self):
        return {'modelBinding':self.model_binding,'dimensions':self.dimensions,'search':self.search,
                'representation':'vector','metric':'cosine','projection':'none'}


def verify_migration_tree(root, assert_current):
    """Defense-in-depth; host release/asset verification remains mandatory."""
    root=Path(root)
    assert_current()
    if root.is_symlink() or not root.is_dir():
        raise ValueError('migration directory required')
    paths=sorted(root.rglob('*'));rows=[];used=0
    for path in paths:
        assert_current()
        if path.is_symlink():raise ValueError('migration symlink')
        if path.is_dir():continue
        fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        try:
            before=os.fstat(fd)
            if not stat.S_ISREG(before.st_mode) or before.st_size>2*1024**2:raise ValueError('migration file admission')
            used+=before.st_size
            if used>8*1024**2 or len(rows)>=116:raise ValueError('migration tree budget')
            content=bytearray()
            while len(content)<=before.st_size:
                block=os.read(fd,min(65536,before.st_size+1-len(content)))
                if not block:break
                content.extend(block)
            after=os.fstat(fd)
            identity=lambda s:(s.st_dev,s.st_ino,s.st_size,s.st_mtime_ns,s.st_ctime_ns)
            if identity(before)!=identity(after)or len(content)!=before.st_size or identity(path.stat())!=identity(after):
                raise ValueError('unstable migration source')
            rows.append((str(path.relative_to(root)),hashlib.sha256(content).hexdigest()))
        finally:os.close(fd)
    digest=hashlib.sha256(json.dumps(rows,separators=(',',':')).encode()).hexdigest()
    if len(rows)!=116 or digest!=MIGRATION_TREE_SHA256 or len(list((root/'versions').glob('*.py')))!=111:
        raise ValueError('unexpected fixed revision tree')
    assert_current()
    return digest


_CATALOG_SQL = '''SELECT jsonb_build_object(
 'relations', (SELECT jsonb_agg(jsonb_build_array(c.relname,c.relkind,pg_get_userbyid(c.relowner)) ORDER BY c.relname)
   FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1),
 'columns', (SELECT jsonb_agg(jsonb_build_array(c.relname,a.attname,format_type(a.atttypid,a.atttypmod),a.attnotnull,a.attidentity,a.attgenerated,pg_get_expr(d.adbin,d.adrelid)) ORDER BY c.relname,a.attnum)
   FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_attribute a ON a.attrelid=c.oid
   LEFT JOIN pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum
   WHERE n.nspname=$1 AND a.attnum>0 AND NOT a.attisdropped AND c.relkind IN ('r','p')),
 'constraints', (SELECT jsonb_agg(jsonb_build_array(c.relname,x.conname,pg_get_constraintdef(x.oid,true),x.convalidated) ORDER BY c.relname,x.conname)
   FROM pg_constraint x JOIN pg_class c ON c.oid=x.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1),
 'indexes', (SELECT jsonb_agg(jsonb_build_array(c.relname,pg_get_indexdef(i.indexrelid),i.indisvalid,i.indisready) ORDER BY c.relname)
   FROM pg_index i JOIN pg_class c ON c.oid=i.indexrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1),
 'functions', (SELECT jsonb_agg(jsonb_build_array(p.proname,pg_get_function_identity_arguments(p.oid),pg_get_functiondef(p.oid),pg_get_userbyid(p.proowner)) ORDER BY p.proname,pg_get_function_identity_arguments(p.oid))
   FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=$1 AND p.prokind IN ('f','p')),
 'triggers', (SELECT jsonb_agg(jsonb_build_array(c.relname,t.tgname,t.tgenabled,pg_get_triggerdef(t.oid,true)) ORDER BY c.relname,t.tgname)
   FROM pg_trigger t JOIN pg_class c ON c.oid=t.tgrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=$1 AND NOT t.tgisinternal)
)::text'''


def catalog_digest(connection):
    # Deparser qualification depends on search_path. Keep this transaction-local
    # and canonical so a NEW connection can attest the same physical schema.
    connection.exec_driver_sql('SET LOCAL search_path TO pg_catalog,public')
    text=connection.exec_driver_sql(_CATALOG_SQL,(SCHEMA,)).scalar_one()
    if type(text)is not str or len(text.encode())>4*1024**2:raise ValueError('native schema catalog budget')
    canonical=json.dumps(json.loads(text),sort_keys=True,separators=(',',':'),ensure_ascii=False)
    return hashlib.sha256(canonical.encode()).hexdigest()


def _apply_new_empty_index_policy(connection,policy,assert_create_authorized):
    """Planned first-index bootstrap, NEVER upgrade/reuse a populated schema.

    Run every original revision unchanged with its historical384 schema first.
    Then, before any bank/fact is admitted, remove that fresh empty bootstrap ANN
    index and set the explicit native4096exact/1024HNSW policy. Not error fallback.
    """
    assert_create_authorized()
    if connection.exec_driver_sql(f'SELECT EXISTS(SELECT 1 FROM "{SCHEMA}".banks)').scalar_one():
        raise ValueError('index creation requires a new empty schema')
    columns=connection.exec_driver_sql('''SELECT c.relname,a.attname,format_type(a.atttypid,a.atttypmod)
      FROM pg_attribute a JOIN pg_class c ON c.oid=a.attrelid JOIN pg_namespace n ON n.oid=c.relnamespace
      JOIN pg_type t ON t.oid=a.atttypid WHERE n.nspname=$1 AND c.relkind IN ('r','p') AND a.attnum>0 AND NOT a.attisdropped AND t.typname='vector'
      ORDER BY c.relname,a.attname''',(SCHEMA,)).all()
    if {(r[0],r[1])for r in columns}!={('memory_units','embedding'),('mental_models','embedding')}:
        raise ValueError('unexpected native vector columns')
    for table,column,typ in columns:
        if typ!='vector(384)'or connection.exec_driver_sql(f'SELECT EXISTS(SELECT 1 FROM "{SCHEMA}"."{table}")').scalar_one():
            raise ValueError('nonempty or unexpected native vector schema')
    indexes=connection.exec_driver_sql('''SELECT c.relname,t.relname,am.amname FROM pg_index i
      JOIN pg_class c ON c.oid=i.indexrelid JOIN pg_class t ON t.oid=i.indrelid
      JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_am am ON am.oid=c.relam
      WHERE n.nspname=$1 AND am.amname IN ('hnsw','ivfflat','diskann','vchordrq','scann') ORDER BY c.relname''',(SCHEMA,)).all()
    for index,table,method in indexes:
        if table not in ('memory_units','mental_models')or method!='hnsw'or not re.fullmatch(r'idx_[a-z0-9_]{1,59}',index):
            raise ValueError('unexpected bootstrap ANN index')
        assert_create_authorized();connection.exec_driver_sql(f'DROP INDEX "{SCHEMA}"."{index}"')
    for table,column,_ in columns:
        assert_create_authorized()
        connection.exec_driver_sql(f'ALTER TABLE "{SCHEMA}"."{table}" ALTER COLUMN "{column}" TYPE vector({policy.dimensions})')
    if policy.search=='hnsw':
        for table in ('memory_units','mental_models'):
            assert_create_authorized()
            connection.exec_driver_sql(f'CREATE INDEX "pion_{table}_embedding" ON "{SCHEMA}"."{table}" USING hnsw (embedding vector_cosine_ops)')


def run_owned_migrations(request_from_owned_thread, migration_root, policy, assert_current, assert_create_authorized):
    """Return a stamp for HOST core storage; not a self-authenticating memory marker.

    Failures leave any committed prefix intact; do not rerun, stamp, repair or
    rebuild it. This entrypoint refuses every pre-existing target namespace.
    Physical thread/producer join remains the bootstrap/supervisor's obligation.
    """
    if type(policy)is not IndexPolicy:raise ValueError('explicit index policy required')
    assert_current();assert_create_authorized();verify_migration_tree(migration_root,assert_current)
    from alembic.config import Config
    from alembic.script import ScriptDirectory
    from alembic.runtime.environment import EnvironmentContext
    cfg=Config();cfg.set_main_option('script_location',str(Path(migration_root).absolute()).replace('%','%%'))
    cfg.set_main_option('target_schema',SCHEMA)
    script=ScriptDirectory.from_config(cfg)
    heads=script.get_heads();revisions=list(script.walk_revisions())
    if heads!=[EXPECTED_HEAD] or len(revisions)!=111:raise ValueError('unexpected native revision graph')
    applied=[]
    def record_step(ctx,step,heads,run_args):
        assert_current()
        if step.is_stamp:raise ValueError('stamp forbidden')
        applied.extend(step.up_revision_ids)
    db=Connection(request_from_owned_thread,assert_current).open();engine=None
    try:
        engine=create_owned_engine(db)
        with engine.connect()as connection:
            exists=connection.exec_driver_sql('SELECT EXISTS(SELECT 1 FROM pg_namespace WHERE nspname=$1)',(SCHEMA,)).scalar_one()
            if exists:raise ValueError('pre-existing/partial native schema is not adopted or repaired')
            extensions=connection.exec_driver_sql("SELECT extname,extversion FROM pg_extension WHERE extname IN ('vector','pg_trgm','btree_gin') ORDER BY extname").all()
            if [tuple(r)for r in extensions]!=[('btree_gin','1.3'),('pg_trgm','1.6'),('vector','0.8.7')]:
                raise ValueError('host must explicitly prepare fixed extensions first')
            assert_create_authorized()
            connection.exec_driver_sql(f'CREATE SCHEMA "{SCHEMA}"')
            connection.exec_driver_sql(f'SET search_path TO "{SCHEMA}",public')
            connection.exec_driver_sql('SET standard_conforming_strings=on')
            connection.commit()
            with EnvironmentContext(cfg,script,fn=lambda rev,ctx:script._upgrade_revs('heads',rev),destination_rev='heads')as context:
                context.configure(connection=connection,version_table_schema=SCHEMA,transaction_per_migration=True,on_version_apply=record_step)
                with context.begin_transaction():context.run_migrations()
            connection.commit()
            head_rows=connection.exec_driver_sql(f'SELECT version_num FROM "{SCHEMA}".alembic_version ORDER BY version_num').all()
            if [r[0]for r in head_rows]!=heads or len(applied)!=111 or set(applied)!={r.revision for r in revisions}:
                raise ValueError('native migration execution/head receipt mismatch')
            _apply_new_empty_index_policy(connection,policy,assert_create_authorized)
            connection.commit()
            stamp={'sourceCommit':SOURCE_COMMIT,'migrationTreeSha256':MIGRATION_TREE_SHA256,'head':heads[0],
                   'revisionsActuallyApplied':len(applied),'schema':SCHEMA,'policy':policy.snapshot(),'catalogSha256':catalog_digest(connection)}
            connection.commit();assert_current()
            return stamp
    finally:
        # Captured host release owns negative rollback, even after fresh denial.
        # Unknown retains the RPC scope; never let disposal manufacture settlement.
        try:db.close()
        finally:
            if engine is not None and not db.unknown:engine.dispose()


def _validate_host_stamp(stamp,policy):
    keys={'sourceCommit','migrationTreeSha256','head','revisionsActuallyApplied','schema','policy','catalogSha256'}
    if type(policy)is not IndexPolicy or type(stamp)is not dict or set(stamp)!=keys:
        raise ValueError('host native stamp shape')
    if any(type(stamp[key])is not str for key in ('sourceCommit','migrationTreeSha256','head','schema','catalogSha256')):
        raise ValueError('host native stamp scalar type')
    snapshot=policy.snapshot()
    if type(stamp['policy'])is not dict or set(stamp['policy'])!=set(snapshot)or any(type(stamp['policy'][key])is not type(value) for key,value in snapshot.items()):
        raise ValueError('host native stamp policy type')
    if (stamp['sourceCommit']!=SOURCE_COMMIT or stamp['migrationTreeSha256']!=MIGRATION_TREE_SHA256
        or stamp['head']!=EXPECTED_HEAD or type(stamp['revisionsActuallyApplied'])is not int
        or stamp['revisionsActuallyApplied']!=111 or stamp['schema']!=SCHEMA
        or stamp['policy']!=policy.snapshot()or type(stamp['catalogSha256'])is not str
        or not re.fullmatch(r'[0-9a-f]{64}',stamp['catalogSha256'])):
        raise ValueError('host native stamp identity/policy mismatch')


def attest_owned_schema(request_from_owned_thread,migration_root,policy,expected_stamp,assert_current,assert_stamp_authorized):
    """Read-only schema reopening against an independently captured HOST core stamp.

    Never read/accept a self-reported memory marker as authority. The host callback
    must attest the exact stamp/database/index owner and generation from core, not
    a JSON ID/hash. A mismatch fails closed: no upgrade, reindex or fallback to the
    create path. This helper is not production-wired merely by existing.
    """
    if type(expected_stamp)is not dict:raise ValueError('host native stamp shape')
    expected_stamp=expected_stamp.copy()
    if type(expected_stamp.get('policy'))is dict:expected_stamp['policy']=expected_stamp['policy'].copy()
    _validate_host_stamp(expected_stamp,policy)
    assert_current();assert_stamp_authorized(expected_stamp)
    verify_migration_tree(migration_root,assert_current)
    db=Connection(request_from_owned_thread,assert_current).open();engine=None
    try:
        engine=create_owned_engine(db)
        with engine.connect()as connection:
            connection.exec_driver_sql('SET TRANSACTION READ ONLY')
            heads=connection.exec_driver_sql(f'SELECT version_num FROM "{SCHEMA}".alembic_version ORDER BY version_num').all()
            if [r[0]for r in heads]!=[EXPECTED_HEAD] or catalog_digest(connection)!=expected_stamp['catalogSha256']:
                raise ValueError('native schema differs from authoritative host stamp')
            connection.commit();assert_current();assert_stamp_authorized(expected_stamp)
            return dict(expected_stamp)
    finally:
        try:db.close()
        finally:
            if engine is not None and not db.unknown:engine.dispose()
