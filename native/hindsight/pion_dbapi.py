# SPDX-License-Identifier: MIT
"""PEP249 facade for owned Alembic work over the captured private SQL RPC.

Import/construct do no I/O. No DSN, socket, driver discovery or reconnect. SQLAlchemy
is imported only by the explicit engine factory. A scope spans all commands and
transactions until host-confirmed release; IDs are correlation, never authority.
"""
from __future__ import annotations
import re
import threading
from pion_database import KnownRpcError, UnknownSqlWork, encode_parameter, _result


class Error(Exception):
    pass
class Warning(Exception):
    pass
class InterfaceError(Error):
    pass
class DatabaseError(Error):
    def __init__(self, sqlstate=None):
        super().__init__('controlled migration SQL failed')
        self.pgcode = self.sqlstate = sqlstate
class DataError(DatabaseError):
    pass
class OperationalError(DatabaseError):
    pass
class IntegrityError(DatabaseError):
    pass
class InternalError(DatabaseError):
    pass
class ProgrammingError(DatabaseError):
    pass
class NotSupportedError(DatabaseError):
    pass


def split_statements(text):
    """Split unparameterized scripts, respecting PostgreSQL literals/comments.

    Keep every statement's original bytes. Dollar-quoted procedural bodies stay a
    single command. This is NOT a general SQL authorization/filtering boundary.
    """
    if type(text) is not str or not text.strip() or '\x00' in text or len(text.encode()) > 8*1024**2:
        raise ProgrammingError()
    start = i = 0
    statements = []
    has_code = False
    while i < len(text):
        c = text[i]
        if text.startswith('--', i):
            end = text.find('\n', i+2)
            i = len(text) if end < 0 else end+1
        elif text.startswith('/*', i):
            depth = 1; i += 2
            while i < len(text) and depth:
                if text.startswith('/*', i):
                    depth += 1; i += 2
                elif text.startswith('*/', i):
                    depth -= 1; i += 2
                else:
                    i += 1
            if depth:
                raise ProgrammingError()
        elif c in ('\'', '"'):
            has_code = True
            quote = c
            escapes = quote == '\'' and i > 0 and text[i-1] in 'eE' and (i < 2 or not (text[i-2].isalnum() or text[i-2] == '_'))
            i += 1
            while True:
                if i >= len(text):
                    raise ProgrammingError()
                if escapes and text[i] == '\\':
                    i += 2
                elif text[i] == quote:
                    i += 1
                    if i < len(text) and text[i] == quote:
                        i += 1
                    else:
                        break
                else:
                    i += 1
        elif c == '$' and (match := re.match(r'\$(?:[A-Za-z_][A-Za-z_0-9]*)?\$', text[i:])):
            has_code = True
            tag = match.group(0)
            end = text.find(tag, i+len(tag))
            if end < 0:
                raise ProgrammingError()
            i = end+len(tag)
        elif c == ';':
            if has_code:
                statements.append(text[start:i])
            i += 1; start = i; has_code = False
        else:
            has_code = has_code or not c.isspace()
            i += 1
        if len(statements) > 256:
            raise ProgrammingError()
    if has_code:
        statements.append(text[start:])
    if not statements or len(statements) > 256:
        raise ProgrammingError()
    return statements


class Connection:
    def __init__(self, request_from_owned_thread, assert_current):
        if not callable(request_from_owned_thread) or not callable(assert_current):
            raise ValueError('captured RPC and live authority required')
        self._request, self._assert_current = request_from_owned_thread, assert_current
        self._scope = self._thread = None
        self._quoted_name_type = None
        self._closed = self._unknown = self._transaction = self._autocommit = False
    @property
    def unknown(self):
        return self._unknown
    @property
    def actual_pending(self):
        return self._scope is not None or self._unknown
    @property
    def autocommit(self):
        return self._autocommit
    @autocommit.setter
    def autocommit(self, value):
        self._check()
        if type(value) is not bool or self._transaction:
            raise InterfaceError('isolation change inside transaction')
        self._autocommit = value
    def _check(self, negative=False):
        if self._closed or self._unknown:
            raise InterfaceError('migration connection unavailable')
        if self._thread is not None and self._thread != threading.get_ident():
            raise InterfaceError('migration connection used by another thread')
        if not negative:
            self._assert_current()
    def open(self):
        self._check()
        if self._scope is not None:
            raise InterfaceError('migration scope already acquired')
        self._thread = threading.get_ident()
        try:
            response = self._request('sql.acquire', {})
            if type(response) is not dict or set(response) != {'scope'} or type(response['scope']) is not str or not 1 <= len(response['scope']) <= 512:
                raise UnknownSqlWork('invalid acquire receipt')
            self._scope = response['scope']
        except KnownRpcError as error:
            if error.code == 'quarantined':
                self._unknown = True
            raise
        except BaseException:
            self._unknown = True
            raise
        return self
    def _encode_parameter(self, value):
        # SQLAlchemy reflection binds quoted_name, a known str subclass. Do not
        # use arbitrary __str__ or relax the shared strict wire codec.
        remaining = 8192
        def normalize(item, depth=0):
            nonlocal remaining
            remaining -= 1
            if remaining < 0 or depth > 8:
                raise ValueError('migration parameter node budget')
            if self._quoted_name_type is not None and type(item) is self._quoted_name_type:
                return str.__str__(item)
            if type(item) in (list, tuple):
                if len(item) > 8192:
                    raise ValueError('migration parameter array budget')
                return [normalize(part, depth+1) for part in item]
            return item
        return encode_parameter(normalize(value))
    def _raw(self, text, values=()):
        self._check()
        if self._scope is None:
            raise InterfaceError('explicit open required')
        parameters = [self._encode_parameter(v) for v in values]
        try:
            value = self._request('sql.query', {'scope':self._scope, 'text':text, 'values':parameters})
            rows = _result(value)
            if 'commandTag' not in value:
                raise UnknownSqlWork('missing real CommandComplete')
            return value, rows
        except KnownRpcError as error:
            if error.code == 'quarantined':
                self._unknown = True
            raise DatabaseError(error.sqlstate) from None
        except BaseException:
            self._unknown = True
            raise
    def _begin(self):
        if not self._autocommit and not self._transaction:
            raw, _ = self._raw('BEGIN ISOLATION LEVEL READ COMMITTED')
            if raw['commandTag'] != 'BEGIN':
                self._unknown = True
                raise UnknownSqlWork('invalid BEGIN receipt')
            self._transaction = True
    def cursor(self):
        self._check()
        return Cursor(self)
    def commit(self):
        self._check()
        if self._transaction:
            raw, _ = self._raw('COMMIT')
            if raw['commandTag'] not in ('COMMIT', 'ROLLBACK'):
                self._unknown = True
                raise UnknownSqlWork('invalid COMMIT receipt')
            self._transaction = False
            if raw['commandTag'] != 'COMMIT':
                raise DatabaseError()
    def rollback(self):
        self._check()
        if self._transaction:
            raw, _ = self._raw('ROLLBACK')
            if raw['commandTag'] != 'ROLLBACK':
                self._unknown = True
                raise UnknownSqlWork('invalid ROLLBACK receipt')
            self._transaction = False
    def close(self):
        # Host release owns negative ROLLBACK even if normal SQL is now denied.
        if self._closed:
            return
        self._check(negative=True)
        if self._scope is not None:
            try:
                reply = self._request('sql.release', {'scope':self._scope})
                if reply is not None:
                    raise UnknownSqlWork('invalid release receipt')
            except BaseException:
                self._unknown = True
                raise
            self._scope = None
        self._transaction = False
        self._closed = True


class Cursor:
    arraysize = 1
    def __init__(self, connection):
        self.connection = connection
        self.description = self.statusmessage = None
        self.rowcount = -1
        self._rows, self._position, self._closed = [], 0, False
    def _check(self):
        if self._closed:
            raise InterfaceError('closed migration cursor')
        self.connection._check()
    def execute(self, operation, parameters=None):
        self._check()
        if parameters is None:
            parameters = ()
        if type(parameters) not in (tuple, list) or len(parameters) > 8192:
            raise ProgrammingError()
        # Fully validate before BEGIN; no regex substitution of SQLAlchemy binds.
        for parameter in parameters:
            self.connection._encode_parameter(parameter)
        statements = split_statements(operation)
        if len(statements) > 1 and parameters:
            raise NotSupportedError()
        self.connection._begin()
        for statement in statements:
            raw, rows = self.connection._raw(statement, parameters)
            self.description = [(f['name'], f['oid'], None, None, None, None, None) for f in raw['fields']] or None
            self.rowcount = raw['rowCount'] if raw['rowCount'] is not None else -1
            self.statusmessage = raw['commandTag']
            self._rows = [tuple(row.values()) for row in rows]
            self._position = 0
        return self
    def executemany(self, operation, sequence):
        self._check()
        if type(sequence) not in (list, tuple) or len(sequence) > 8192:
            raise ProgrammingError()
        if self.connection.autocommit:
            raise NotSupportedError()
        # Validate the entire batch before issuing the first command.
        for parameters in sequence:
            if type(parameters) not in (tuple, list):
                raise ProgrammingError()
            for value in parameters:
                self.connection._encode_parameter(value)
        count = 0
        for parameters in sequence:
            self.execute(operation, parameters)
            count = -1 if count < 0 or self.rowcount < 0 else count+self.rowcount
        self.rowcount = count
        return self
    def fetchone(self):
        self._check()
        if self.description is None:
            raise ProgrammingError()
        if self._position >= len(self._rows):
            return None
        row = self._rows[self._position]; self._position += 1
        return row
    def fetchmany(self, size=None):
        self._check()
        size = self.arraysize if size is None else size
        if type(size) is not int or not 0 <= size <= 8192:
            raise ProgrammingError()
        result = []
        while len(result) < size:
            row = self.fetchone()
            if row is None:
                break
            result.append(row)
        return result
    def fetchall(self):
        return self.fetchmany(8192)
    def close(self):
        self._rows = []; self._closed = True
    def setinputsizes(self, *args):
        self._check()
    def setoutputsize(self, *args):
        self._check()


class DBAPI:
    apilevel, threadsafety, paramstyle = '2.0', 0, 'numeric_dollar'
    Error, Warning = Error, Warning
    InterfaceError, DatabaseError = InterfaceError, DatabaseError
    DataError, OperationalError, IntegrityError = DataError, OperationalError, IntegrityError
    InternalError, ProgrammingError, NotSupportedError = InternalError, ProgrammingError, NotSupportedError


def create_owned_engine(connection):
    """Explicit factory, on the bootstrap-owned migration thread only.

    Construct Core Engine directly: do not run create_engine driver discovery,
    PGDialect.initialize, psycopg hooks, a URL creator, or a connection pool.
    The generic dialect compiles $n binds; it never connects to a database itself.
    """
    if type(connection) is not Connection or connection._scope is None:
        raise InterfaceError('opened owned migration connection required')
    connection._check()
    from sqlalchemy.engine import Engine, URL
    from sqlalchemy.dialects.postgresql.base import PGDialect
    from sqlalchemy.pool import StaticPool
    from sqlalchemy.sql.elements import quoted_name
    connection._quoted_name_type = quoted_name
    class OwnedDialect(PGDialect):
        driver = 'pion'
        supports_statement_cache = True
        def get_isolation_level_values(self, dbapi_connection):
            # Generic PGDialect omits AUTOCOMMIT: it is a driver capability.
            # This owned facade explicitly implements it for Alembic's audited
            # concurrent-index blocks. Other isolation modes remain unsupported.
            return ('READ COMMITTED', 'AUTOCOMMIT')
        def set_isolation_level(self, dbapi_connection, level):
            if level not in ('READ COMMITTED', 'AUTOCOMMIT'):
                raise NotSupportedError()
            dbapi_connection.autocommit = level == 'AUTOCOMMIT'
        def get_isolation_level(self, dbapi_connection):
            return 'READ COMMITTED'
        def get_default_isolation_level(self, dbapi_connection):
            return 'READ COMMITTED'
    cursor = connection.cursor()
    try:
        cursor.execute("SELECT current_setting('server_version_num')::integer")
        version = cursor.fetchone()
        if version != (180006,) or cursor.fetchone() is not None:
            raise NotSupportedError()
    finally:
        cursor.close()
    connection.commit()
    dialect = OwnedDialect(dbapi=DBAPI, paramstyle='numeric_dollar')
    dialect.server_version_info = (18, 6)
    dialect.default_schema_name = 'public'
    dialect.default_isolation_level = 'READ COMMITTED'
    # StaticPool has one captured creator, no URL/DSN, reconnect or replacement.
    supplied = False
    def creator():
        nonlocal supplied
        if supplied:
            raise InterfaceError('migration creator cannot reconnect')
        supplied = True
        return connection
    pool = StaticPool(creator=creator, reset_on_return=None)
    return Engine(pool, dialect, URL.create('postgresql+pion'), hide_parameters=True)
