# SPDX-License-Identifier: MIT
"""Captured Bot-bank/workspace constraints for native Hindsight facts.

Tags/IDs/context identity are negative constraints, not authentication. The owned
Node FD receiver still checks its real writer, Bot/workspace, source and model
approval on every SQL/model/embedding request. No internal/MCP/wildcard widening.
"""
from pion_service import _copy
from pion_memory import identifier, fact_id, bank_tag, scope_tags, source_document, assert_visible


def bind_operation_scope(command, assert_current):
    from hindsight_api.extensions.operation_validator import OperationValidatorExtension, ValidationResult
    from hindsight_api.engine.search.tags import TagGroupLeaf
    from hindsight_api.models import RequestContext
    c = _copy(command, 128 * 1024)
    action = c.get('action')
    actions = ('initialize', 'list', 'get', 'remember', 'update', 'forget', 'retain', 'recall', 'getDocumentMetadata')
    if action not in actions:
        raise ValueError('unexposed native action')
    captured_bank = identifier(c['bankId'])
    bank = captured_bank if action != 'initialize' else None
    tags = scope_tags(c)
    documents = []
    if action == 'retain':
        if type(c.get('documents')) is not list or not 1 <= len(c['documents']) <= 8:
            raise ValueError('native source document budget')
        documents = [source_document(d, c, ordinary=True) for d in c['documents']]
    elif action == 'remember':
        keys = ('documentId', 'operationId', 'content', 'context', 'metadata', 'tags', 'fingerprint')
        documents = [source_document({k: c[k] for k in keys}, c, ordinary=False)]
    write_tags = set(t for d in documents for t in d['tags'])
    contexts = {}

    def context(ids):
        assert_current()
        if type(ids) is not list or ids != [bank] or bank is None or len(contexts) >= 32:
            raise PermissionError('uncaptured native context')
        value = RequestContext(allowed_bank_ids=[bank])
        contexts[id(value)] = value
        return value

    def captured(ctx):
        assert_current()
        value = ctx.request_context
        if (contexts.get(id(value)) is not value or getattr(value, 'internal', True)
                or getattr(value, 'mcp_authenticated', True) or value.allowed_bank_ids != [bank] or ctx.bank_id != bank):
            raise PermissionError('unowned native context/bank')

    def authorize_fact(raw):
        assert_current()
        if action not in ('update', 'forget') or fact_id(raw['id']) != fact_id(c['id']):
            raise PermissionError('uncaptured native fact write')
        assert_visible(raw, c)
        write_tags.update(raw['tags'])

    # Only the service's fresh, locked get can bind existing read-only tags for
    # a body edit. Commands cannot widen the write scope with a wildcard/None.
    context.authorize_fact = authorize_fact

    class CapturedValidator(OperationValidatorExtension):
        async def resolve_tag_scope(self, ctx):
            captured(ctx)
            groups = [TagGroupLeaf(tags=[bank_tag(c)], match='all_strict')]
            if tags != [bank_tag(c)]:
                groups.append(TagGroupLeaf(tags=tags, match='any_strict'))
            return groups

        async def resolve_write_tag_scope(self, ctx):
            captured(ctx)
            return sorted(write_tags)

        async def validate_retain(self, ctx):
            captured(ctx)
            if (action not in ('remember', 'retain') or type(ctx.contents) is not list
                    or len(ctx.contents) != 1 or ctx.contents[0] not in documents):
                return ValidationResult.reject('Native retain scope denied')
            return ValidationResult.accept()

        async def validate_recall(self, ctx):
            captured(ctx)
            return ValidationResult.accept() if action == 'recall' else ValidationResult.reject('Native recall scope denied')

        async def validate_reflect(self, ctx):
            captured(ctx)
            return ValidationResult.reject('Native reflect scope denied')

        async def validate_bank_read(self, ctx):
            captured(ctx)
            allowed = {'get_memory_unit', 'get_bank_config'}
            if action in ('list', 'retain', 'remember'):
                allowed.add('list_memory_units')
            if action in ('retain', 'remember', 'getDocumentMetadata'):
                allowed.add('get_document')
            return ValidationResult.accept() if ctx.operation in allowed else ValidationResult.reject('Native bank read denied')

        async def validate_bank_write(self, ctx):
            captured(ctx)
            return (ValidationResult.accept() if action == 'update' and ctx.operation == 'update_memory_unit'
                    else ValidationResult.reject('Native background/admin write denied'))

        async def validate_memory_update(self, ctx):
            captured(ctx)
            allowed = (action == 'update' and fact_id(ctx.memory_id) == fact_id(c['id'])
                       and ctx.text == c['content'] and ctx.state is None and ctx.edits_fields)
            return ValidationResult.accept() if allowed else ValidationResult.reject('Native fact edit denied')

        async def validate_consolidate(self, ctx):
            captured(ctx)
            return ValidationResult.reject('No implicit Native consolidation')

    return CapturedValidator({}), context
