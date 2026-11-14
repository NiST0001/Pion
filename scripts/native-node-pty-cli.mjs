#!/usr/bin/env node
import { runNativeNodePtyCli } from './native-node-pty.mjs'
try { console.log(JSON.stringify(await runNativeNodePtyCli(process.argv.slice(2)), null, 2)) }
catch (error) { console.error(`Native node-pty: ${error.message}`); process.exitCode = 1 }
