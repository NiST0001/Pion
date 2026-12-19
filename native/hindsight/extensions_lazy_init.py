# SPDX-License-Identifier: MIT
"""Fixed public extension interfaces, lazy: no unused MCP/HTTP implementation load.

Build-time exact-input replacement only; see vendor-patches.json. No plugin is
loaded or authorized here. The private bootstrap still rejects user extensions.
"""
from importlib import import_module

_PION_EXTENSIONS_LAZY_V1 = True
_EXPORTS = {}
for _module,_names in (
    ('hindsight_api.extensions.bank_tables','BankScopedTable'),
    ('hindsight_api.extensions.base','Extension'),
    ('hindsight_api.extensions.context','DefaultExtensionContext ExtensionContext'),
    ('hindsight_api.extensions.http','HttpExtension'),
    ('hindsight_api.extensions.loader','load_extension'),
    ('hindsight_api.extensions.mcp','MCPExtension'),
    ('hindsight_api.extensions.memory_defense','DefenseAction DefenseDecision DefensePolicy MemoryDefenseExtension PolicyRule apply_redaction parse_policy'),
    ('hindsight_api.extensions.operation_validator','BankListContext BankListResult BankListScope BankReadContext BankReadOperation BankWriteContext BankWriteOperation ConsolidateContext ConsolidateResult CreateBankContext FileConvertResult MemoryCurationAction MemoryUpdateContext MemoryUpdateResult MentalModelGetContext MentalModelGetResult MentalModelRefreshContext MentalModelRefreshResult OperationValidationError OperationValidatorExtension PrecheckContext PrecheckOperation RecallContext RecallResult ReflectContext ReflectResultContext RetainAttachmentInfo RetainContext RetainResult TagScopeContext ValidationResult'),
    ('hindsight_api.extensions.tenant','AuthenticationError Tenant TenantContext TenantExtension'),
    ('hindsight_api.models','RequestContext'),
    ('hindsight_api.worker.exceptions','DeferOperation'),
):
    for _name in _names.split():_EXPORTS[_name]=_module
__all__ = 'Extension BankScopedTable load_extension ExtensionContext DefaultExtensionContext HttpExtension MCPExtension DeferOperation OperationValidationError OperationValidatorExtension PrecheckContext PrecheckOperation RecallContext RecallResult ReflectContext ReflectResultContext RetainAttachmentInfo RetainContext RetainResult ValidationResult BankListContext BankListResult BankListScope BankReadContext BankReadOperation BankWriteContext BankWriteOperation TagScopeContext CreateBankContext ConsolidateContext ConsolidateResult FileConvertResult MemoryCurationAction MemoryUpdateContext MemoryUpdateResult MentalModelGetContext MentalModelGetResult MentalModelRefreshContext MentalModelRefreshResult AuthenticationError RequestContext Tenant TenantContext TenantExtension DefenseAction DefenseDecision DefensePolicy MemoryDefenseExtension PolicyRule apply_redaction parse_policy'.split()


def __getattr__(name):
    module=_EXPORTS.get(name)
    if module is None:raise AttributeError(name)
    value=getattr(import_module(module),name)
    globals()[name]=value
    return value


def __dir__():
    return sorted(__all__)
