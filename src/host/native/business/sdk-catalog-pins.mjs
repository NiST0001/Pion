import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { join } from 'node:path'

const commonCoding = {
  'utils/json.js': 'af872ad0c998359d86a61b0b60079f39c2bb8aac94bfcc9e084db42c5b889782',
  'utils/text.js': 'e5520be5740ddb7d67ebd09ef33ea2aee2e360925593ad3a7842b6534304a0f3'
}
// Pin the directly imported modules and the model schema inputs for each audited pair.
// This is a compatibility gate over trusted installed/staged libraries, not a dependency-closure attestation.
const pins = new Map(Object.entries({
  '1.4.0': {
    coding: {
      'core/model-config.js': 'b4ecb1165c328fdb5f8b767519f2b632c31737f86d0ce1d7a05959e7c8354d93',
      'core/provider-composer.js': '7ec4af06726158fa34377bed34fbb378d2d39c5c9d51ae5640ac459a4c78bec4',
      ...commonCoding
    },
    ai: {
      'providers/all.js': 'b152eb706e7968debded248f538fda008869e93fea2042ba089fe64793c40340',
      'providers/compat-schema.js': 'c1f0ee32fd1fb32a003d38b38e5b369bb4088e596050b0fce4b25fe1173cea8f',
      'providers/model-schema.js': 'cab7de29fa76728a436979e228c41e8c6abce999477f2c98fa7e2c97b6ef3cf7'
    }
  },
  '1.10.0': {
    coding: {
      'core/model-config.js': 'f03200776dbefa9171da850724e2e2eb20d865768feb0cb3f5b9e5f3260d13fe',
      'core/provider-composer.js': 'b12d8250a2cc2b7da2690ba5de590eaed130b260e14875280143f1a60f81aee2',
      'core/pi-ai-schemas.js': '1bb7c31c57b5af6282b406679c5bc2b10f1d5009b62491fb72f3c069cec98874',
      ...commonCoding
    },
    ai: {
      'providers/all.js': 'e1f34813a8a47dd0f56a8cacd33fdb270b38a31bb47d92600f4283e75e382ba7',
      'providers/compat-schema.js': '0d2552e22645dc970ce723f00c4e970f5ee3aff77122cbbbb0451680dbb45f6b',
      'providers/model-schema.js': 'cb185ea62592e67a5bd0f3439e2c4c512786697351901d42c988310ac863f870'
    }
  },
  '1.5.2': {
    coding: {
      'core/model-config.js': 'f03200776dbefa9171da850724e2e2eb20d865768feb0cb3f5b9e5f3260d13fe',
      'core/provider-composer.js': '98facdd61bdb741804f8f303c5b2661db7f40b64a8ec0ef4767df0d71ec03608',
      'core/pi-ai-schemas.js': '1bb7c31c57b5af6282b406679c5bc2b10f1d5009b62491fb72f3c069cec98874',
      ...commonCoding
    },
    ai: {
      'providers/all.js': '659c1eac079ce2bd0f695afa092c3aae16322bd25edb316cb0c2be225fc2badf',
      'providers/compat-schema.js': '962a8e5cb874fb8ecbf713665c2bfd2ce937456e47dbec115a97f3e709a68df9',
      'providers/model-schema.js': 'a8013ceaedd0105cbd2af886779d62f2691fbe202b16588ef2a977f35fa5270e'
    }
  }
}))

/** Read-only. The host supplies its bounded reader; packagers can use pinned candidate snapshots. */
export async function checkSdkCatalog({ codingRoot, aiRoot }, expectedVersion, readBytes = readFile) {
  const readPackage = async (root) => JSON.parse((await readBytes(join(root, 'package.json'))).toString('utf8'))
  const coding = await readPackage(codingRoot)
  const ai = await readPackage(aiRoot)
  const pin = pins.get(coding?.version)
  if (coding?.name !== '@earendil-works/pi-coding-agent' || ai?.name !== '@earendil-works/pi-ai') {
    throw new Error('Model catalog SDK package identity mismatch')
  }
  if (!pin || ai.version !== coding.version || (expectedVersion !== undefined && coding.version !== expectedVersion)) {
    throw new Error('Model catalog SDK version unsupported or mismatched')
  }
  for (const [root, files] of [[aiRoot, pin.ai], [codingRoot, pin.coding]]) {
    for (const [file, hash] of Object.entries(files)) {
      if (createHash('sha256').update(await readBytes(join(root, 'dist', file))).digest('hex') !== hash) {
        throw new Error(`Model catalog SDK source mismatch: ${file}`)
      }
    }
  }
  return {
    all: join(aiRoot, 'dist/providers/all.js'),
    config: join(codingRoot, 'dist/core/model-config.js'),
    composer: join(codingRoot, 'dist/core/provider-composer.js'),
    json: join(codingRoot, 'dist/utils/json.js'),
    text: join(codingRoot, 'dist/utils/text.js')
  }
}
