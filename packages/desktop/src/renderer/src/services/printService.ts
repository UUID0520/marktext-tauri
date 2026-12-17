import { rewriteHtmlAssetUrls } from '@/platform'

const IMAGE_LOAD_TIMEOUT_MS = 5000

class MarkdownPrint {
  private container: HTMLElement | null = null
  private afterPrintHandler: (() => void) | null = null
  private activeTimers = new Set<ReturnType<typeof setTimeout>>()

  private waitForImage(img: HTMLImageElement): Promise<void> {
    if (!img.getAttribute('src') || img.complete) {
      return Promise.resolve()
    }
    return new Promise<void>((resolve) => {
      const done = (): void => {
        clearTimeout(timer)
        this.activeTimers.delete(timer)
        img.removeEventListener('load', done)
        img.removeEventListener('error', done)
        resolve()
      }
      const timer = setTimeout(done, IMAGE_LOAD_TIMEOUT_MS)
      this.activeTimers.add(timer)
      img.addEventListener('load', done, { once: true })
      img.addEventListener('error', done, { once: true })
    })
  }

  /**
   * Prepare document export and append a hidden print container to the window.
   * Everything outside of this hidden print container will be hidden with display: none.
   *
   * @param html HTML string from `exportStyledHTML`, whose local images the
   *   engine has already resolved to `file://` URLs (GH#678).
   * @param dir Text direction to mirror onto the container. `innerHTML` drops
   *   the exporter's outer `<html dir=…>` shell and the container is a sibling
   *   of `.editor-wrapper`, so RTL documents print LTR unless we set it here
   *   (#4833). LTR is the default and stays implicit.
   */
  async renderMarkdown(html: string, dir?: string): Promise<void> {
    this.clearup()
    const printContainer = document.createElement('article')
    printContainer.classList.add('print-container')
    if (dir === 'rtl' || dir === 'auto') {
      printContainer.setAttribute('dir', dir)
    }
    this.container = printContainer
    // Rewrite local `file://` image URLs before parsing HTML so WebView never rejects them.
    printContainer.innerHTML = rewriteHtmlAssetUrls(html)

    document.body.appendChild(printContainer)

    this.afterPrintHandler = () => this.clearup()
    window.addEventListener('afterprint', this.afterPrintHandler, { once: true })

    const images = Array.from(printContainer.querySelectorAll('img'))
    // The print container is hidden on screen, so layout does not request its fonts.
    await Promise.all([
      document.fonts.load('16px "Noto Music"', '𝅗𝅥𝅘𝅥𝅯'),
      document.fonts.load('16px "Noto Sans Math"', '⏜⏝'),
      ...images.map((img) => this.waitForImage(img))
    ])
    await document.fonts.ready
  }

  clearup(): void {
    if (this.afterPrintHandler) {
      window.removeEventListener('afterprint', this.afterPrintHandler)
      this.afterPrintHandler = null
    }
    for (const timer of this.activeTimers) {
      clearTimeout(timer)
    }
    this.activeTimers.clear()
    if (this.container) {
      this.container.remove()
      this.container = null
    }
  }
}

export default MarkdownPrint
