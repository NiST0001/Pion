import { createHash } from 'node:crypto'
import type { Client } from 'pg'

export const digest = (value: unknown) => createHash('sha256').update(JSON.stringify(value)).digest('hex')

export async function initializeCore(db: Client) {
  await db.query(`CREATE SCHEMA pion;
    CREATE TABLE pion.bots (id text PRIMARY KEY, organization_id text, status text, name text, description text,
      instructions text, model jsonb, tools jsonb, settings jsonb);
    CREATE TABLE pion.workspace_bindings (id text PRIMARY KEY, organization_id text, canonical_cwd text);
    CREATE TABLE pion.bot_workspace_bindings (bot_id text, workspace_binding_id text, position integer,
      PRIMARY KEY(bot_id,workspace_binding_id));
    CREATE TABLE pion.bot_conversations (bot_id text PRIMARY KEY, workspace_binding_id text, session_id text, session_path text)`)
}

export async function initializeCognition(db: Client) {
  await db.query(`CREATE SCHEMA pion_vector;
    CREATE EXTENSION vector SCHEMA pion_vector;
    GRANT USAGE ON SCHEMA pion_vector TO pion_cognition;
    SET ROLE pion_cognition;
    CREATE SCHEMA pion_cognition_memory;
    CREATE TABLE pion_cognition_memory.facts (id uuid PRIMARY KEY, organization_id text, bot_id text,
      workspace_binding_id text, content text, revision bigint, weight integer, confidence integer,
      embedding pion_vector.vector, model_binding text, dimensions integer)`)
}
