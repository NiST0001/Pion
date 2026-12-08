import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = file => readFileSync(new URL(`../../native/gpui/src/backend_workspace/${file}.rs`, import.meta.url), 'utf8')
const picker = source('project_picker')
const workbench = source('workbench_navigation')

function method(text, name) {
  const match = text.match(new RegExp(`^    (?:pub[^ ]* )?fn ${name}\\([\\s\\S]*?^    }`, 'm'))
  assert.ok(match, `missing ${name}`)
  return match[0]
}

test('project Select uses the parked-draft gate at dispatch and settlement', () => {
  const select = method(picker, 'project_select')
  const tick = method(picker, 'project_picker_tick')
  const ready = method(workbench, 'workbench_switch_ready')
  const navigation = method(workbench, 'workbench_navigation_ready')
  const draftGate = /\b(?:DraftReceipt|workbench_draft|editor_ready|empty_draft|completed_backend_draft_receipt)\b/
  for (const text of [picker, ready, navigation]) assert.doesNotMatch(text, draftGate)
  assert.match(select, /workbench_destination_pending\(\)[\s\S]*?workbench_switch_ready\(&source, source\.revision,[\s\S]*?source\.revision\.checked_add\(1\)[\s\S]*?reserve_workbench_selection\(&source, revision\)/)
  assert.match(tick, /retired: false[\s\S]*?workbench_switch_ready\(source, next\.revision,[\s\S]*?\*retired = true/)
  assert.match(ready, /workbench_navigation_ready\([\s\S]*?navigation_blocked\([\s\S]*?backend_draft_has_preedit\([\s\S]*?question_composing\(/)
})

test('retiring a project Select keeps the flight until its own settlement', () => {
  const tick = method(picker, 'project_picker_tick')
  const event = method(picker, 'project_picker_event')
  assert.doesNotMatch(tick, /flight\s*=|flight\.take\(/)
  assert.match(event, /r\.connection_epoch == self\.chat\.epoch\(\) && r\.ticket == flight\.ticket && r\.method == flight\.method/)
  assert.match(event, /self\.project_picker_tick\([\s\S]*?self\.project_picker\.flight\.take\(\)/)
  assert.match(event, /if !retired && value\.is_some_and\(\|v\| v\["phase"\] == "accepted" && v\["target"\] == next\.target\.wire\(next\.revision\)\)\s*&& self\.finish_workbench_selection\(/)
  assert.match(event, /cancel_workbench_reservation\(&source, next\.revision\)[\s\S]*?recover_workbench_selection\(&source, next\.revision\)/)
})
