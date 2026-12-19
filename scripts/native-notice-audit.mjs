// Fixed inputs from the current source audit. All notice and attribution refs
// must already have been checked against the candidate's actual byte snapshot.
const pion = [['MIT', 'Oneiron project license', 'ff5f987e4374b082deafc6ea8248eefa9aafdd3003adfdf8ae71f0b8c57ab1aa']]
const pins = {
  'oneiron@0.1.0': pion,
  'pion-native-dev@0.1.0': pion,
  'pion-raytrace-lab@0.1.0': pion,
  'pion-ui@0.1.0': pion,
  'gpui-pre-wgpu@0.3.10': [
    ['Apache-2.0', 'GPUI WGPU Apache text', '752daf2fb234ca4a1fa372c073fe127f44b7b90fd2529ae44273a64f9d53da7a'],
    ['MIT', 'Microsoft Terminal shader adaptation', '7df20dcdf9197e9945c14858d41c60f11b52b93e5b69e2b63416b874d598d322', true],
  ],
  'wayland-protocols@0.32.13': [
    ['MIT', 'Wayland protocols COPYING', 'f1a2b233e8a9a71c40f4aa885be08a0842ac85bb8588703c1dd7e6e6502e3124'],
    ['MIT', 'Wayland xdg-shell copyright', '08fd771f993367ab945922838e5ef68bc58202eca5da64709ce5fe69af956e7d'],
  ],
  '@earendil-works/pi-mcp@1.4.0': [
    ['MIT', 'Pi 1.4.0 root license', '4f6a1985796db5225e3b1e59972bd47e07a27a0748427cb3d3c8fbf39f9311f0'],
    ['MIT', 'Pi MCP bundled SDK notice', '5e13dbbc1d120fc2a03cecde7c91424ae2d7de11b63d58ded2f4431e261ee50d', true],
  ],
}

export function verifyKnownNativeNotices(component, platform) {
  const { ecosystem, name, version, notices } = component
  const id = `${name}@${version}`
  // The current Linux GPUI source imports KDE blur bindings directly. Listing
  // gpui-pre-linux while dropping the Plasma row does not clear the blocker.
  if ((ecosystem === 'cargo' && id === 'wayland-protocols-plasma@0.3.12') ||
      (ecosystem === 'cargo' && id === 'gpui-pre-linux@0.3.10' && platform === 'linux')) {
    throw new Error('License evidence: unresolved redistribution scope: wayland-protocols-plasma@0.3.12 KDE blur XML (LGPL-2.1-or-later) and generated bindings')
  }
  const isFork = id === 'gpui-pre-wgpu@0.3.10' && ['project', 'cargo'].includes(ecosystem)
  const isWayland = id === 'wayland-protocols@0.32.13' && ecosystem === 'cargo'
  const isMcp = id === '@earendil-works/pi-mcp@1.4.0' && ecosystem === 'npm'
  const required = isFork || isWayland || isMcp || (ecosystem === 'project' && pins[id] === pion) ? pins[id] : []
  for (const [license, description, sha256, supplemental] of required) {
    if (!notices.some(n => n.license === license && n.sha256 === sha256 && (!supplemental || n.supplemental === true))) {
      throw new Error(`License evidence: missing pinned notice for ${id}: ${description}`)
    }
  }
  // Preserve the XML's exact terms separately from the crate's SPDX branch.
  if (ecosystem === 'cargo' && id === 'wayland-protocols-wlr@0.3.12' &&
      !component.attributions?.some(n => n.sha256 === '6a7c254b83fdeab39a53e1522a529fd05751e6f5eb794679740bb9393a43db3e')) {
    throw new Error(`License evidence: missing layer-shell attribution for ${id}`)
  }
}
