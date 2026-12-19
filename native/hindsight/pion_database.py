# SPDX-License-Identifier: MIT
"""Owned host SQL facade for the pinned Hindsight DatabaseBackend API.

Import is stdlib-only. No socket, DSN, asyncpg pool, SQLAlchemy engine, environment,
model, migration or app import. rpc is an injected *captured host operation* channel,
not an arbitrary endpoint. IDs correlate; they do not authorize. This facade does
not prove every upstream producer/DDL path is patched or install an extension.
"""
from __future__ import annotations

import asyncio
import datetime as dt
import decimal
import json
import math
import re
import sys
import uuid
from contextlib import asynccontextmanager

_LIMIT = 8 * 1024 * 1024
_ARRAYS = {1000: 16, 1005: 21, 1007: 23, 1016: 20, 1009: 25, 1015: 1043,
           1021: 700, 1022: 701, 1231: 1700, 1115: 1114, 1182: 1082,
           1185: 1184, 199: 114, 3807: 3802, 2951: 2950}


class KnownRpcError(Exception):
    """Only constructed from a complete, validated response on the captured channel."""
    def __init__(self, code, sqlstate=None):
        super().__init__("controlled SQL request failed")
        self.code, self.sqlstate = code, sqlstate


class UnknownSqlWork(RuntimeError):
    pass


def _text(value):
    if len(value.encode("utf-8", "strict")) > _LIMIT or "\x00" in value:
        raise ValueError("SQL text budget")
    return value


def encode_parameter(value, depth=0):
    """Text protocol, never Python pickle, arbitrary __str__, or SQL interpolation."""
    kind = type(value)
    if value is None or kind is bool:
        return value
    if kind is str:
        return _text(value)
    if kind is int:
        # Passing Python's arbitrary precision integer as JSON number would lose
        # int64 precision in Node before it ever reaches PostgreSQL.
        return str(value)
    if kind is float:
        if not math.isfinite(value):
            raise ValueError("nonfinite parameter")
        return repr(value)
    if kind is decimal.Decimal:
        if not value.is_finite() or len(value.as_tuple().digits) > 8192:
            raise ValueError("decimal parameter budget")
        return _text(str(value))
    if kind is uuid.UUID:
        return str(value)
    if kind in (dt.datetime, dt.date, dt.time):
        return value.isoformat()
    if kind is bytes:
        if len(value) > _LIMIT // 2 - 2:
            raise ValueError("bytea budget")
        return "\\x" + value.hex()
    if kind in (list, tuple):
        if depth >= 8 or len(value) > 8192:
            raise ValueError("array budget")
        parts = []
        used = 2
        for item in value:
            if item is None:
                part = "NULL"
            elif type(item) in (list, tuple):
                part = encode_parameter(item, depth + 1)
            else:
                scalar = encode_parameter(item, depth + 1)
                if scalar is True:
                    scalar = "true"
                elif scalar is False:
                    scalar = "false"
                part = '"' + scalar.replace("\\", "\\\\").replace('"', '\\"') + '"'
            used += len(part.encode("utf-8")) + 1
            if used > _LIMIT:
                raise ValueError("array budget")
            parts.append(part)
        return "{" + ",".join(parts) + "}"
    raise ValueError("unsupported SQL parameter type")


def _array(text, oid):
    # No eval/ast evaluation. Handle quoted NULL, escapes and nested arrays.
    position = 0
    def parse(depth):
        nonlocal position
        if depth > 8 or position >= len(text) or text[position] != "{":
            raise ValueError("array protocol")
        position += 1
        values = []
        if position < len(text) and text[position] == "}":
            position += 1
            return values
        while position < len(text):
            if len(values) >= 8192:
                raise ValueError("array count")
            if text[position] == "{":
                value = parse(depth + 1)
            else:
                quoted = text[position] == '"'
                if quoted:
                    position += 1
                chars = []
                ended = not quoted
                while position < len(text):
                    char = text[position]
                    if char == "\\":
                        position += 1
                        if position >= len(text):
                            raise ValueError("array escape")
                        chars.append(text[position]); position += 1
                    elif quoted and char == '"':
                        position += 1; ended = True; break
                    elif not quoted and char in ",}":
                        break
                    else:
                        chars.append(char); position += 1
                if not ended:
                    raise ValueError("array quotation")
                token = "".join(chars)
                value = None if not quoted and token == "NULL" else decode_cell(token, oid)
            values.append(value)
            if position >= len(text):
                raise ValueError("unterminated array")
            char = text[position]; position += 1
            if char == "}":
                return values
            if char != ",":
                raise ValueError("array separator")
        raise ValueError("unterminated array")
    # Explicit lower bounds are metadata, not executable expressions.
    if text.startswith("["):
        match = re.match(r"(?:\[-?\d+:-?\d+\]){1,8}=", text)
        if not match:
            raise ValueError("array bounds")
        position = match.end()
    value = parse(0)
    if position != len(text):
        raise ValueError("array trailing data")
    return value


def decode_cell(value, oid):
    if value is None:
        return None
    if type(value) is not str or type(oid) is not int:
        raise ValueError("raw SQL cell")
    if oid in _ARRAYS:
        return _array(value, _ARRAYS[oid])
    if oid in (20, 21, 23, 26):
        if not re.fullmatch(r"-?\d{1,32}", value):
            raise ValueError("integer protocol")
        return int(value)
    if oid == 16:
        if value not in ("t", "f"):
            raise ValueError("boolean protocol")
        return value == "t"
    if oid == 1700:
        return decimal.Decimal(value)
    if oid in (700, 701):
        return float(value)
    if oid == 2950:
        return uuid.UUID(value)
    if oid in (1114, 1184):
        return dt.datetime.fromisoformat(value)
    if oid == 1082:
        return dt.date.fromisoformat(value)
    if oid in (1083, 1266):
        return dt.time.fromisoformat(value)
    if oid == 17 and value.startswith("\\x"):
        return bytes.fromhex(value[2:])
    # asyncpg's default JSON/JSONB codec is text. Hindsight parse_json() owns JSON
    # parsing. Unknown extension OIDs (including vector) must not be guessed.
    return value


class ResultRow:
    __slots__ = ("_keys", "_values", "_indices")
    def __init__(self, keys, values):
        self._keys, self._values = tuple(keys), tuple(values)
        self._indices = {key: index for index, key in enumerate(keys)}
    def __getitem__(self, key):
        return self._values[key if type(key) is int else self._indices[key]]
    def keys(self):
        return list(self._keys)
    def values(self):
        return list(self._values)
    def items(self):
        return list(zip(self._keys, self._values))
    def get(self, key, default=None):
        return self[key] if key in self._indices else default
    def __contains__(self, key):
        return key in self._indices
    def __len__(self):
        return len(self._values)


def _result(value):
    if type(value) is not dict or not {"fields", "rows", "command", "rowCount"} <= set(value) or set(value) - {"fields", "rows", "command", "rowCount", "commandTag"}:
        raise ValueError("raw SQL result shape")
    fields, rows, count = value["fields"], value["rows"], value["rowCount"]
    if type(fields) is not list or len(fields) > 1024 or type(rows) is not list or len(rows) > 8192:
        raise ValueError("SQL result count")
    keys, oids = [], []
    for field in fields:
        if type(field) is not dict or set(field) != {"name", "oid"} or type(field["name"]) is not str or type(field["oid"]) is not int or not 0 <= field["oid"] <= 0xffffffff:
            raise ValueError("SQL field")
        keys.append(field["name"]); oids.append(field["oid"])
    if type(value["command"]) is not str or not re.fullmatch(r"[A-Z][A-Z0-9_ ]{0,63}", value["command"]):
        raise ValueError("SQL command")
    if "commandTag" in value and (type(value["commandTag"]) is not str or not re.fullmatch(r"[A-Z][A-Z0-9_ ]{0,95}", value["commandTag"]) or value["commandTag"].split(" ")[0] != value["command"]):
        raise ValueError("SQL command tag")
    if count is not None and (type(count) is not int or not 0 <= count <= 9007199254740991):
        raise ValueError("SQL count")
    # Bound before decoding decimal/arrays or constructing ResultRows.
    if len(json.dumps(value, ensure_ascii=False, allow_nan=False).encode("utf-8")) > _LIMIT:
        raise ValueError("SQL result bytes")
    result = []
    for row in rows:
        if type(row) is not list or len(row) != len(fields):
            raise ValueError("SQL row shape")
        result.append(ResultRow(keys, [decode_cell(cell, oid) for cell, oid in zip(row, oids)]))
    return result


def _identifier(value):
    if type(value) is not str or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]{0,62}(?:\.[A-Za-z_][A-Za-z0-9_]{0,62})?", value):
        raise ValueError("SQL identifier")
    return ".".join('"' + part + '"' for part in value.split("."))


class PionConnection:
    backend_type = "postgresql"
    def __init__(self, backend, scope):
        self._backend, self._scope = backend, scope
        self._closed = False
        self._depth = 0
        self._savepoint = 0
        self._release_task = None
    def parse_json(self, value):
        if type(value) is str:
            try:
                return json.loads(value)
            except ValueError:
                return value
        return value
    async def _query(self, query, args, timeout):
        if timeout is not None and (type(timeout) not in (int, float) or not math.isfinite(timeout) or timeout <= 0):
            raise ValueError("positive finite SQL wait timeout required")
        if self._closed or type(query) is not str or len(args) > 128:
            raise ValueError("closed/invalid SQL query")
        values, used = [], len(_text(query).encode("utf-8"))
        for value in args:
            encoded = encode_parameter(value)
            used += len(str(encoded).encode("utf-8")) + 8
            if used > _LIMIT:
                raise ValueError("SQL parameter bytes")
            values.append(encoded)
        payload = {"scope": self._scope, "text": query, "values": values}
        if len(json.dumps(payload, ensure_ascii=False).encode("utf-8")) > _LIMIT:
            raise ValueError("SQL request bytes")
        async def actual():
            value = await self._backend._request("sql.query", payload)
            try:
                return value, _result(value)
            except Exception:
                # Receipt arrived, but its shape cannot attest protocol state.
                self._backend._unknown = True
                raise UnknownSqlWork("invalid SQL response") from None
        if timeout is None:
            return await actual()
        # A caller deadline withdraws delivery, NEVER cancels/replays SQL or
        # releases its scope. Join and validate the late real receipt first;
        # malformed/unknown SQL remains quarantined instead of becoming timeout.
        task = asyncio.create_task(actual())
        try:
            return await asyncio.wait_for(asyncio.shield(task), timeout)
        except (asyncio.TimeoutError, asyncio.CancelledError):
            await self._backend._join(task)
            raise
    async def execute(self, query, *args, timeout=None):
        value, _ = await self._query(query, args, timeout)
        if "commandTag" in value:
            return value["commandTag"]
        command, count = value["command"], value["rowCount"]
        if command not in ("SELECT", "INSERT", "UPDATE", "DELETE", "BEGIN", "COMMIT", "ROLLBACK", "SAVEPOINT", "RELEASE"):
            raise ValueError("complete command tag required")
        if count is None:
            return command
        return f"INSERT 0 {count}" if command == "INSERT" else f"{command} {count}"
    async def fetch(self, query, *args, timeout=None):
        return (await self._query(query, args, timeout))[1]
    async def fetchrow(self, query, *args, timeout=None):
        rows = await self.fetch(query, *args, timeout=timeout)
        return rows[0] if rows else None
    async def fetchval(self, query, *args, column=0, timeout=None):
        if type(column) is not int or not 0 <= column < 1024:
            raise ValueError("SQL column")
        row = await self.fetchrow(query, *args, timeout=timeout)
        return row[column] if row is not None else None
    async def execute_rows_affected(self, query, *args, timeout=None):
        value, _ = await self._query(query, args, timeout)
        return value["rowCount"] or 0
    @asynccontextmanager
    async def transaction(self):
        self._savepoint += 1
        nested = self._depth > 0
        name = f"pion_sp_{self._savepoint}"
        await self.execute(f'SAVEPOINT "{name}"' if nested else "BEGIN")
        self._depth += 1
        try:
            yield self
        except BaseException:
            try:
                self._backend._check()
                await self.execute(f'ROLLBACK TO SAVEPOINT "{name}"' if nested else "ROLLBACK")
                if nested:
                    await self.execute(f'RELEASE SAVEPOINT "{name}"')
            except BaseException:
                # An expired owner cannot issue arbitrary SQL, even a self-labelled
                # cleanup query. Only captured host sql.release can rollback then.
                await self.release()
            raise
        else:
            try:
                await self.execute(f'RELEASE SAVEPOINT "{name}"' if nested else "COMMIT")
            except BaseException:
                await self.release()
                raise
        finally:
            self._depth -= 1
    async def executemany(self, query, args, *, timeout=None):
        if type(args) not in (list, tuple) or len(args) > 8192:
            raise ValueError("batch size")
        # asyncpg executemany is atomic even without an outer transaction.
        async with self.transaction():
            for row in args:
                if type(row) not in (list, tuple):
                    raise ValueError("batch row")
                await self.execute(query, *row, timeout=timeout)
    async def copy_records_to_table(self, table_name, *, records, columns, timeout=None):
        if type(columns) not in (list, tuple) or not 1 <= len(columns) <= 128:
            raise ValueError("copy columns")
        table, cols = _identifier(table_name), ",".join(_identifier(c) for c in columns)
        if any("." in c for c in columns) or len(set(columns)) != len(columns):
            raise ValueError("copy columns")
        placeholders = ",".join(f"${i+1}" for i in range(len(columns)))
        if type(records) not in (list, tuple) or any(len(row) != len(columns) for row in records):
            raise ValueError("copy row width")
        await self.executemany(f"INSERT INTO {table} ({cols}) VALUES ({placeholders})", records, timeout=timeout)
    async def release(self):
        if self._release_task is None:
            self._closed = True
            self._release_task = asyncio.create_task(self._backend._request("sql.release", {"scope": self._scope}, negative=True))
        try:
            await self._backend._join(self._release_task)
        except asyncio.CancelledError:
            # _join propagated only after the actual release task settled. A
            # genuinely cancelled inner transport already marks unknown itself.
            raise
        except BaseException:
            self._backend._unknown = True
            raise UnknownSqlWork("captured scope release unconfirmed") from None


class PionBackend:
    backend_type = "postgresql"
    supports_partial_indexes = supports_bm25 = supports_unnest = supports_pg_trgm = True
    supports_worker_poller = False
    def __init__(self, rpc, assert_current):
        if not callable(rpc) or not callable(assert_current):
            raise ValueError("captured RPC and live authority required")
        self._rpc, self._authority = rpc, assert_current
        self._accepting, self._ready, self._unknown = True, False, False
        self._pending, self._connections, self._owners = set(), set(), {}
        self._lock, self._waiters = asyncio.Lock(), 0
        self._close_task = None
        self._contexts_drained = asyncio.Event()
        self._contexts_drained.set()
        self._connection_type = PionConnection
        self._postgres_error_factory = None
    @property
    def is_ready(self):
        return self._ready and self._accepting and not self._unknown
    @property
    def actual_pending(self):
        return self._unknown or bool(self._pending or self._connections or self._waiters)
    def _check(self):
        if not self.is_ready:
            raise KnownRpcError("closed" if not self._accepting else "not-open")
        self._authority()
    async def initialize(self, dsn, *, min_size=1, max_size=1, command_timeout=0, acquire_timeout=0, statement_cache_size=0, init_callback=None):
        if not self._accepting or self._unknown or self._ready:
            raise KnownRpcError("closed")
        if dsn != "pion://memory" or min_size != 1 or max_size != 1 or command_timeout != 0 or acquire_timeout != 0 or statement_cache_size != 0 or init_callback is not None:
            raise ValueError("unsupported pool/DSN/timer/callback configuration")
        self._authority()
        self._ready = True  # Facade readiness only; host already owns actual lease.
    async def _join(self, task):
        cancelled = False
        while True:
            try:
                value = await asyncio.shield(task)
                break
            except asyncio.CancelledError:
                if task.done() and task.cancelled():
                    self._unknown = True
                    raise UnknownSqlWork("transport task cancellation is not SQL completion") from None
                cancelled = True
        if cancelled:
            raise asyncio.CancelledError()
        return value
    async def _request(self, operation, payload, *, negative=False, capture=None):
        if self._unknown:
            raise UnknownSqlWork("SQL quarantined")
        if not negative:
            self._check()
        task = asyncio.create_task(self._rpc(operation, payload))
        self._pending.add(task)
        settled = False
        cancelled = False
        try:
            while True:
                try:
                    value = await asyncio.shield(task)
                    break
                except asyncio.CancelledError:
                    if task.done() and task.cancelled():
                        raise UnknownSqlWork("transport task cancelled") from None
                    cancelled = True
            settled = True
            if capture is not None:
                capture(value)  # Record a late acquired scope BEFORE propagating cancellation.
            if cancelled:
                raise asyncio.CancelledError()
            if not negative:
                self._check()
            return value
        except KnownRpcError as error:
            settled = error.code != "quarantined"
            if not settled:
                self._unknown = True
            if error.code == "sql-error" and self._postgres_error_factory is not None:
                raise self._postgres_error_factory(error.sqlstate) from None
            raise
        except asyncio.CancelledError:
            raise
        except Exception:
            if not settled:
                self._unknown = True
            raise
        finally:
            if settled:
                self._pending.discard(task)
    @asynccontextmanager
    async def acquire(self):
        self._check()
        task = asyncio.current_task()
        if task in self._owners:
            yield self._owners[task]
            return
        if self._waiters >= 32:
            raise KnownRpcError("busy")
        self._waiters += 1
        self._contexts_drained.clear()
        locked, connection = False, None
        try:
            await self._lock.acquire(); locked = True
            self._check()
            def capture(value):
                nonlocal connection
                if type(value) is not dict or set(value) != {"scope"} or type(value["scope"]) is not str or not re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", value["scope"]):
                    self._unknown = True
                    raise UnknownSqlWork("invalid acquire response")
                connection = self._connection_type(self, value["scope"])
                self._connections.add(connection); self._owners[task] = connection
            await self._request("sql.acquire", {}, capture=capture)
            yield connection
        finally:
            try:
                if connection is not None:
                    await connection.release()
                    self._connections.discard(connection); self._owners.pop(task, None)
            finally:
                self._waiters -= 1
                if not self._waiters:
                    self._contexts_drained.set()
                if locked:
                    self._lock.release()
    @asynccontextmanager
    async def transaction(self):
        async with self.acquire() as connection:
            async with connection.transaction():
                yield connection
    def get_pool(self):
        self._check()
        return self  # NEVER a raw asyncpg pool or DSN escape hatch.
    def normalize_schema(self, schema):
        return schema
    def run_migrations(self, dsn, *, schema=None):
        raise RuntimeError("controlled migration runner not wired; do not stamp a fake head")
    def create_task_backend(self, **kwargs):
        raise RuntimeError("unowned background producer disabled")
    async def shutdown(self):
        if self._close_task is None:
            self._accepting = False
            self._close_task = asyncio.create_task(self._close())
        await self._join(self._close_task)
    async def _close(self):
        while self._pending and not self._unknown:
            await asyncio.gather(*tuple(self._pending), return_exceptions=True)
            await asyncio.sleep(0)  # Let actual receipt finalizers retire their entries.
        if self._unknown:
            raise UnknownSqlWork("unknown SQL retains host lease")
        for connection in tuple(self._connections):
            await connection.release()
            self._connections.discard(connection)
        await self._contexts_drained.wait()
        self._owners.clear()
        self._ready = False


def create_database_backend(rpc, assert_current, *, postgres_error_factory=None):
    """Explicit trusted-bootstrap factory; reuses upstream ABC and PG DataAccessOps.

    This imports only after the host's pinned-package/provenance gate. It does not
    load main/server/CLI or invoke any migration/driver connection. Full MemoryEngine
    assembly must still replace direct DDL/migration/producers, not merely this factory.
    """
    # Upstream engine/__init__ eagerly imports the entire application before even
    # db.base. The verified bootstrap MUST load the recorded lazy-export patch first.
    # Checking its marker is only compatibility, never replacement of release trust.
    engine = sys.modules.get("hindsight_api.engine")
    if engine is None or engine.__dict__.get("_PION_ENGINE_LAZY_V1") is not True:
        raise RuntimeError("verified lazy engine bootstrap required before database factory")
    from hindsight_api.engine.db.base import DatabaseBackend, DatabaseConnection
    class OwnedConnection(PionConnection, DatabaseConnection):
        pass
    class OwnedBackend(PionBackend, DatabaseBackend):
        pass
    backend = OwnedBackend(rpc, assert_current)
    backend._connection_type = OwnedConnection
    # Full bootstrap supplies asyncpg's error-class factory (not a connection).
    # It may not pretend generic known errors preserve every upstream isinstance
    # branch; unsupported compatibility is rejected by service admission.
    if postgres_error_factory is not None and not callable(postgres_error_factory):
        raise ValueError("PostgreSQL error factory")
    backend._postgres_error_factory = postgres_error_factory
    return backend
