// @vitest-environment jsdom
import '@testing-library/jest-dom/vitest'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { Markdown } from '../../../src/renderer/src/features/chat/Markdown'
import { BROWSER_URL_MAX_LENGTH } from '../../../src/shared/browser'

// DOM-only tests: the API is a stub; no system browser is invoked.
function setup(text: string, readOnly = false) {
  const navigate = vi.fn().mockResolvedValue(undefined)
  vi.stubGlobal('pion', { openExternalLink: navigate })
  const view = render(<Markdown text={text} readOnly={readOnly} />)
  return { ...view, navigate }
}

function activate(link: HTMLElement, type = 'click', init: MouseEventInit = {}) {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, ...init })
  fireEvent(link, event)
  return event
}

describe('Markdown explicit external links', () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals() })

  it('dispatches GitHub links only on activation while retaining copyable hrefs', () => {
    const open = vi.spyOn(window, 'open').mockImplementation(() => null)
    const urls = ['https://github.com/NiST0001/Pion', 'https://github.com/NiST0001/Pion/releases']
    const { navigate } = setup(`[项目](${urls[0]})\n\n[发布](${urls[1]})`)
    const links = screen.getAllByRole('link')
    fireEvent.mouseOver(links[0])
    expect(navigate).not.toHaveBeenCalled()
    links.forEach((link, index) => {
      expect(link).toHaveAttribute('href', urls[index])
      expect(link).not.toHaveAttribute('target')
      expect(activate(link).defaultPrevented).toBe(true)
      expect(navigate).toHaveBeenNthCalledWith(index + 1, urls[index])
    })
    expect(navigate).toHaveBeenCalledTimes(2)
    expect(open).not.toHaveBeenCalled()
  })

  it.each([{ ctrlKey: true }, { metaKey: true }, { shiftKey: true }, { altKey: true }])(
    'dispatches modified clicks once and prevents native navigation: %j', (modifier) => {
      const { navigate } = setup('[链接](https://example.test/path)')
      const link = screen.getByRole('link', { name: '链接' })
      expect(activate(link, 'click', modifier).defaultPrevented).toBe(true)
      expect(navigate).toHaveBeenCalledExactlyOnceWith('https://example.test/path')
    }
  )

  it('dispatches middle clicks once, blocks other auxiliary navigation, and preserves copy-link context menus', () => {
    const { navigate } = setup('[链接](https://example.test/path)')
    const link = screen.getByRole('link')
    expect(activate(link, 'auxclick', { button: 1 }).defaultPrevented).toBe(true)
    expect(navigate).toHaveBeenCalledExactlyOnceWith('https://example.test/path')
    expect(activate(link, 'auxclick', { button: 2 }).defaultPrevented).toBe(true)
    expect(activate(link, 'contextmenu', { button: 2 }).defaultPrevented).toBe(false)
    expect(navigate).toHaveBeenCalledTimes(1)
  })

  it('accepts native keyboard-generated clicks and repeated activation of the same URL', () => {
    const { navigate } = setup('[链接](https://example.test/path)')
    const link = screen.getByRole('link')
    // Browsers activate anchors with a button-zero, detail-zero click on Enter.
    // jsdom does not implement that keyboard default action.
    expect(activate(link, 'click', { detail: 0 }).defaultPrevented).toBe(true)
    expect(activate(link).defaultPrevented).toBe(true)
    expect(navigate.mock.calls).toEqual([['https://example.test/path'], ['https://example.test/path']])
  })

  it('shows unavailable without an API service and prevents fallback', () => {
    const open = vi.spyOn(window, 'open').mockImplementation(() => null)
    vi.stubGlobal('pion', undefined)
    render(<Markdown text="[链接](https://example.test/path)" />)
    expect(screen.getByRole('status')).toHaveTextContent('系统浏览器服务不可用')
    const link = screen.getByRole('link')
    expect(link).toHaveAttribute('href', 'https://example.test/path')
    expect(link).not.toHaveAttribute('target')
    expect(activate(link).defaultPrevented).toBe(true)
    expect(activate(link, 'auxclick', { button: 1 }).defaultPrevented).toBe(true)
    expect(open).not.toHaveBeenCalled()
  })

  it('shows a safe failure without exposing sensitive helper errors or falling back', async () => {
    const open = vi.spyOn(window, 'open').mockImplementation(() => null)
    const { navigate } = setup('[链接](https://example.test/path)')
    navigate.mockRejectedValue(new Error('private helper stderr'))
    activate(screen.getByRole('link'))
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('系统浏览器打开失败'))
    expect(screen.queryByText('private helper stderr')).toBeNull()
    expect(open).not.toHaveBeenCalled()
  })

  it('does not open on history rerender, and drops failures from a replaced link owner', async () => {
    const { navigate, rerender } = setup('[旧链接](https://example.test/old)')
    let fail!: (error: Error) => void
    navigate.mockReturnValue(new Promise<void>((_resolve, reject) => { fail = reject }))
    activate(screen.getByRole('link'))
    rerender(<Markdown text="[新链接](https://example.test/new)" />)
    expect(navigate).toHaveBeenCalledTimes(1)
    fail(new Error('old request failed'))
    await waitFor(() => expect(screen.queryByRole('status')).toBeNull())
    expect(screen.getByRole('link')).toHaveAttribute('href', 'https://example.test/new')
    expect(navigate).toHaveBeenCalledTimes(1)
  })

  it.each([
    'about:blank', 'mailto:user@example.test', 'file:///tmp/example', 'javascript:alert',
    '/relative', '../relative', '//example.test/path',
    'https://user:secret@example.test/path', 'https://@example.test/path',
    `https://example.test/${'x'.repeat(BROWSER_URL_MAX_LENGTH)}`
  ])('renders rejected URL as non-navigable text: %s', (url) => {
    const { navigate, container } = setup(`[保留标签](${url})`)
    expect(container).toHaveTextContent('保留标签')
    expect(container.querySelector('a, [href]')).toBeNull()
    fireEvent.click(screen.getByText('保留标签'))
    expect(navigate).not.toHaveBeenCalled()
  })

  it('preserves read-only formatting and text labels without mounting navigation, images or HTML', () => {
    const { navigate, container } = setup(
      '**格式** [链接](https://example.test/path)\n\nhttps://github.com/NiST0001/Pion\n\n'
        + '![图片描述](https://example.test/image.png)\n\n<img src="https://example.test/raw.png" />',
      true
    )
    expect(container.querySelector('strong')).toHaveTextContent('格式')
    expect(container).toHaveTextContent('图片描述')
    expect(container).toHaveTextContent('https://github.com/NiST0001/Pion')
    expect(container.querySelector('a, img, [href], [src]')).toBeNull()
    fireEvent.click(screen.getByText('链接'))
    expect(navigate).not.toHaveBeenCalled()
  })
})
