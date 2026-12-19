# SPDX-License-Identifier: MIT
"""Narrow adapters for native Hindsight facts/documents/operations only.

No import of vendor code, I/O, second content/version/uses store, or recovery on
import. ETags describe the current native fact, not an application revision.
"""
import hashlib
import json
import re
import uuid
from datetime import datetime, timezone

NATIVE_AUTHORITY = 'hindsight-facts-v1'
NATIVE_ANCHOR_DOCUMENT = 'pion-native-schema-anchor-v1'
GENERAL_TAG = 'pion-scope:general'
WORKSPACE_PREFIX = 'pion-workspace:'
BANK_PREFIX = 'pion-bank:'

def utf16_length(value):
    """Match the host DTO's UTF-16 code-unit bounds, independently of UTF-8 bytes."""
    return len(value.encode('utf-16-le', errors='strict')) // 2


def _summary_prefix(value, maximum=1024):
    # Display summaries may be shortened; authoritative content never is. Do
    # not split an astral character at the host's UTF-16 boundary.
    units = 0
    for index, character in enumerate(value):
        units += 2 if ord(character) > 0xffff else 1
        if units > maximum:
            return value[:index]
    return value


def text(value, maximum, blank=False):
    if type(value) is not str or len(value) > maximum or utf16_length(value) > maximum or (not blank and not value.strip()):
        raise ValueError('invalid native fact text')
    value.encode('utf-8', errors='strict')
    if '\x00' in value:
        raise ValueError('NUL in native fact text')
    return value


def identifier(value):
    value = text(value, 128)
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._:-]*', value):
        raise ValueError('invalid native identity')
    return value


def fact_id(value):
    value = text(value, 36)
    if not re.fullmatch(r'[a-fA-F0-9]{8}(?:-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}', value):
        raise ValueError('native fact UUID required')
    return str(uuid.UUID(value))


def fingerprint(value):
    if type(value) is not str or not re.fullmatch('[a-f0-9]{64}', value):
        raise ValueError('native fingerprint required')
    return value


def record(value, required, optional=()):
    if type(value) is not dict or set(value) - set(required) - set(optional) or set(required) - set(value):
        raise ValueError('invalid native fact operation')
    return value


def user_tags(value):
    if type(value) is not list or len(value) > 16:
        raise ValueError('native tag budget')
    tags = [text(v, 64) for v in value]
    if len(set(tags)) != len(tags) or any(v.lower().startswith('pion-') or '*' in v for v in tags):
        raise ValueError('reserved native tag')
    return tags


def bank_tag(command):
    return BANK_PREFIX + identifier(command['bankId'])


def scope_tags(command):
    workspace = command.get('workspaceBindingId')
    # The Bot's management list/detail may inspect all of its workspaces. The
    # exact bank marker still excludes untagged/foreign records. Runtime/action
    # calls bind a workspace and recall always has the stricter general/current
    # workspace intersection; absence is not a cross-workspace recall wildcard.
    if workspace is None and command.get('action') in ('list', 'get', 'update', 'forget', 'getDocumentMetadata'):
        return [bank_tag(command)]
    return [GENERAL_TAG] + ([WORKSPACE_PREFIX + identifier(workspace)] if workspace is not None else [])


def write_tags(command, tags):
    workspace = command.get('workspaceBindingId')
    return [bank_tag(command), GENERAL_TAG if workspace is None else WORKSPACE_PREFIX + identifier(workspace), *user_tags(tags)]


def assert_visible(raw, command):
    tags = raw.get('tags')
    if (type(tags) is not list or len(tags) > 18 or any(type(t) is not str for t in tags)
            or len(set(tags)) != len(tags) or bank_tag(command) not in tags
            or not set(scope_tags(command)).intersection(tags)):
        raise PermissionError('native fact escaped captured Bot/workspace')
    reserved = [t for t in tags if t.lower().startswith('pion-')]
    if any(not t.startswith('pion-') for t in reserved):
        raise PermissionError('native fact has aliased reserved tags')
    user_tags([t for t in tags if not t.lower().startswith('pion-')])
    scopes = [t for t in reserved if t == GENERAL_TAG or t.startswith(WORKSPACE_PREFIX)]
    # Exactly one exact bank and one scope marker: never untagged/global,
    # mixed-workspace, or another Bot's rows, even on management reads.
    if len(reserved) != 2 or len(scopes) != 1:
        raise PermissionError('native fact has uncaptured scope tags')
    if scopes[0] != GENERAL_TAG:
        identifier(scopes[0][len(WORKSPACE_PREFIX):])
    if scope_tags(command) != [bank_tag(command)] and scopes[0] not in scope_tags(command):
        raise PermissionError('native fact has uncaptured workspace')
    if command.get('action') in ('remember', 'retain'):
        expected = GENERAL_TAG if command.get('workspaceBindingId') is None else WORKSPACE_PREFIX + identifier(command['workspaceBindingId'])
        if scopes[0] != expected:
            raise PermissionError('native retained source scope changed')


def fact_applicability(raw, command):
    # Only the stored reserved tags in the captured bank can select scope.
    # Model/fact/document metadata is not a scope or permission receipt.
    assert_visible(raw, command)
    tags = raw['tags']
    if GENERAL_TAG in tags:
        return {'kind': 'general'}
    scopes = [tag for tag in tags if tag.startswith(WORKSPACE_PREFIX)]
    if len(scopes) != 1:
        raise PermissionError('native fact has no exact applicability')
    return {'kind': 'workspace', 'workspaceBindingId': identifier(scopes[0][len(WORKSPACE_PREFIX):])}


def _canonical(raw):
    kind = raw.get('type', raw.get('fact_type'))
    if kind not in ('world', 'experience', 'observation') or raw.get('state', 'valid') != 'valid':
        raise ValueError('unsupported native fact state/type')
    tags = raw.get('tags')
    if type(tags) is not list or len(tags) > 18 or len(set(tags)) != len(tags):
        raise ValueError('invalid native fact tags')
    tags = sorted(text(t, 256) for t in tags)
    # These fields exist in both the pinned list and detail projections. In
    # particular list.updated_at must NOT make its etag disagree with get,
    # whose actual API does not return updated_at/created_at.
    return {'id': fact_id(raw.get('id')), 'content': text(raw.get('text'), 256 * 1024),
            'context': text(raw.get('context') or '', 32 * 1024, True), 'factType': kind,
            'tags': tags, 'documentId': raw.get('document_id'),
            'chunkId': str(raw['chunk_id']) if raw.get('chunk_id') is not None else None,
            'state': raw.get('state', 'valid'), 'editedAt': raw.get('edited_at'),
            'occurredStart': raw.get('occurred_start'), 'occurredEnd': raw.get('occurred_end'),
            'mentionedAt': raw.get('mentioned_at'), 'metadata': raw.get('metadata') or {},
            'sourceIds': sorted(str(v) for v in raw.get('source_memory_ids') or [])}


def fact_etag(raw):
    data = json.dumps(_canonical(raw), sort_keys=True, ensure_ascii=False, separators=(',', ':'), allow_nan=False)
    return hashlib.sha256(data.encode('utf8')).hexdigest()


def fact_summary(raw, command):
    assert_visible(raw, command)
    value = _canonical(raw)
    result = {'id': value['id'], 'etag': fact_etag(raw), 'summary': _summary_prefix(value['content']), 'factType': value['factType']}
    if value['documentId'] is not None:
        result['documentId'] = identifier(value['documentId'])
    return result


def _timestamp(value):
    if type(value) is not str:
        raise ValueError('native timestamp required')
    parsed = datetime.fromisoformat(value.replace('Z', '+00:00'))
    if parsed.tzinfo is None:
        raise ValueError('native timestamp timezone required')
    number = int(parsed.astimezone(timezone.utc).timestamp() * 1000)
    if number < 0:
        raise ValueError('native timestamp out of range')
    return number


def fact_view(raw, command):
    assert_visible(raw, command)
    value = _canonical(raw)
    text(value['content'], 16384)
    text(value['context'], 4096, True)
    # The reserved scope marker is host metadata, not an editable/user tag.
    tags = [t for t in value['tags'] if not t.startswith('pion-')]
    user_tags(tags)
    result = {k: value[k] for k in ('id', 'content', 'context', 'factType')}
    result.update(etag=fact_etag(raw), applicability=fact_applicability(raw, command), tags=tags, sources=[])
    if value['documentId'] is not None:
        document = identifier(value['documentId'])
        source = {'documentId': document}
        # Upstream composes chunk IDs from bank+document; these may exceed the
        # public source-ID budget. Omit this optional identifier rather than
        # shorten/invent it or hide the full fact. Exact document metadata is
        # separately available for provenance checks.
        if value['chunkId'] is not None and len(value['chunkId']) <= 128:
            source['chunkId'] = identifier(value['chunkId'])
        result.update(documentId=document, sources=[source])
    # Only actual native ingest/write clocks, never mentioned/event dates or
    # Pion's wall clock. The pinned detail view generally supplies neither.
    for native, public in (('created_at', 'createdAt'), ('updated_at', 'updatedAt')):
        if raw.get(native) is not None:
            result[public] = _timestamp(raw[native])
    return result


def source_metadata(value, *, ordinary):
    record(value, {'sessionId', 'entryId', 'workspaceBindingId'} if ordinary else (),
           {'sessionId', 'entryId', 'conversationId', 'parentEntryId', 'role', 'kind', 'toolCallId', 'workspaceBindingId'})
    result = {}
    for key, item in value.items():
        if key == 'parentEntryId' and item is None:
            result[key] = None
        else:
            result[key] = identifier(item)
    if ordinary and result.get('kind', 'session') != 'session':
        raise ValueError('ordinary retain needs a real session entry')
    if result.get('role', 'user') not in ('user', 'assistant'):
        raise ValueError('unsupported source role')
    return result


def source_document(value, command, *, ordinary):
    record(value, {'documentId', 'operationId', 'content', 'context', 'metadata', 'tags', 'fingerprint'})
    document = identifier(value['documentId'])
    if document == NATIVE_ANCHOR_DOCUMENT:
        raise ValueError('native schema anchor is not a memory source')
    operation = fact_id(value['operationId'])
    metadata = source_metadata(value['metadata'], ordinary=ordinary)
    if ordinary and metadata['workspaceBindingId'] != identifier(command.get('workspaceBindingId')):
        raise PermissionError('native source escaped captured workspace')
    fp = fingerprint(value['fingerprint'])
    return {'content': text(value['content'], 32768 if ordinary else 16384),
            'context': text(value['context'], 4096, True), 'document_id': document,
            'tags': write_tags(command, value['tags']),
            'metadata': {'pionSource': metadata, 'pionFingerprint': fp, 'pionOperationId': operation}}


def document_metadata(raw, command):
    if raw is None:
        return None
    assert_visible(raw, command)
    metadata = raw.get('document_metadata')
    record(metadata, {'pionSource', 'pionFingerprint', 'pionOperationId'})
    return {'documentId': identifier(raw['id']), 'fingerprint': fingerprint(metadata['pionFingerprint']),
            'operationId': fact_id(metadata['pionOperationId']),
            'source': source_metadata(metadata['pionSource'], ordinary=False)}


async def source_operation(engine, bank, document, expected_child_id=None):
    """Read native operation payloads, never get_operation_status's repair path.

    The queued native child payload survives failures before document creation.
    Looking up stable session/entry metadata also refuses changed operation/doc
    IDs for that source. No recovery/poller/retry or parallel source table.
    """
    from hindsight_api.engine.memory_engine import fq_table
    metadata = document['metadata']
    source = metadata['pionSource']
    probe = {'contents': [{'metadata': {'pionSource': {k: source[k] for k in ('sessionId', 'entryId', 'toolCallId') if k in source}}}]}
    # Non-session manual/action writes are correlated by their host-captured
    # operation ID; an empty source identity must never match every payload.
    identity = 'sessionId' in source and 'entryId' in source
    operation_probe = {'contents': [{'metadata': {'pionOperationId': metadata['pionOperationId']}}]}
    backend = await engine._get_backend()
    async with backend.acquire() as conn:
        rows = await conn.fetch(
            f'SELECT operation_id, operation_type, status, result_metadata, task_payload FROM {fq_table("async_operations")} '
            'WHERE bank_id = $1 AND (operation_id = $2 OR ($3::boolean AND task_payload @> $4::jsonb) '
            'OR task_payload @> $5::jsonb) LIMIT 4',
            bank, uuid.UUID(metadata['pionOperationId']), identity, json.dumps(probe, ensure_ascii=False), json.dumps(operation_probe))
        parents = [r for r in rows if str(r['operation_id']) == metadata['pionOperationId']]
        children = []
        for row in rows:
            payload = conn.parse_json(row['task_payload'])
            if payload is not None:
                if row['operation_type'] != 'retain' or type(payload) is not dict or payload.get('contents') != [document]:
                    raise ValueError('native source fingerprint/identity conflict')
                info = conn.parse_json(row['result_metadata'])
                if type(info) is not dict or info.get('parent_operation_id') != metadata['pionOperationId']:
                    raise ValueError('native source operation conflict')
                children.append(row)
        if len(parents) > 1 or len(children) > 1:
            raise ValueError('native source operation cardinality conflict')
        if not parents:
            if children:
                raise ValueError('native source operation owner conflict')
            return None
        parent = parents[0]
        if parent['operation_type'] != 'batch_retain' or len(children) != 1:
            # Parent+child are created atomically by the pinned submit method.
            # Missing/unknown payloads cannot authorize a replay or new retain.
            raise ValueError('native source operation incomplete')
        if expected_child_id is not None:
            if str(children[0]['operation_id']) != expected_child_id:
                raise PermissionError('uncaptured native retain child')
            if parent['status'] == 'pending' and children[0]['status'] != 'pending':
                raise PermissionError('native retain child is not newly pending')
        if parent['status'] not in ('pending', 'completed', 'failed', 'cancelled', 'processing'):
            raise ValueError('native source status unavailable')
        if parent['status'] == 'completed':
            outcome = conn.parse_json(children[0]['result_metadata'])
            if (children[0]['status'] != 'completed' or type(outcome.get('extraction_errors_count')) is not int
                    or outcome['extraction_errors_count'] != 0 or type(outcome.get('unit_ids_count')) is not int
                    or outcome['unit_ids_count'] < 0):
                raise ValueError('native source completion inconsistent/incomplete')
        return parent['status']


async def run_captured_retain_task(engine, payload, document, bank, context, assert_current):
    """Execute ONLY the new task passed inline by submit_async_retain.

    MemoryEngine.execute_task constructs an internal=True context and contains
    worker retry handling. Neither is appropriate here: keep the captured
    external context and call the original retain pipeline exactly once.
    """
    assert_current()
    allowed = {'type', 'operation_id', 'bank_id', 'contents'}
    # Trace-only propagation is native enqueue bookkeeping, not authority.
    if type(payload) is not dict or set(payload) - allowed - {'_traceparent'}:
        raise PermissionError('uncaptured native task fields')
    if payload.get('type') != 'batch_retain' or payload.get('bank_id') != bank or payload.get('contents') != [document]:
        raise PermissionError('uncaptured native retain task')
    task_id = fact_id(payload.get('operation_id'))
    # The inline source submission must have produced exactly one child. If a
    # configured splitter changes this, refuse before extraction/embedding.
    if await source_operation(engine, bank, document, expected_child_id=task_id) != 'pending':
        raise PermissionError('native retain task is not newly pending')
    assert_current()
    result = await engine.retain_batch_async(bank, [document], request_context=context, operation_id=task_id)
    assert_current()
    # retain_batch_async already performs its native outcome write. Its helper
    # may swallow errors; do NOT call it again (an unknown write is not retry
    # permission). Verify the one actual write before terminalizing this task.
    from hindsight_api.engine.memory_engine import fq_table
    backend = await engine._get_backend()
    async with backend.acquire() as conn:
        row = await conn.fetchrow(f'SELECT result_metadata FROM {fq_table("async_operations")} WHERE operation_id = $1 AND bank_id = $2', uuid.UUID(task_id), bank)
        outcome = conn.parse_json(row['result_metadata']) if row else None
    assert_current()
    if (type(outcome) is not dict or outcome.get('unit_ids_count') != sum(len(group) for group in result)
            or type(outcome.get('extraction_errors_count')) is not int or outcome['extraction_errors_count'] != 0):
        raise RuntimeError('native retain outcome incomplete/failed')
    await engine._mark_operation_completed(task_id)
    assert_current()
    # The upstream completion helpers swallow SQL errors. Their return is not
    # a receipt: read the actual parent/child outcome, without repair.
    if await source_operation(engine, bank, document, expected_child_id=task_id) != 'completed':
        raise RuntimeError('native retain completion unconfirmed')
    return result
