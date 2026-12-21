"""Opt-in cold-load and interaction checks with Python Playwright + Chromium.

Serve website/ on loopback first, e.g. python -m http.server 8000 --bind 127.0.0.1 --directory website
Then run python scripts/smoke_web_try.py [port] [external screenshot directory].
"""
from pathlib import Path
import sys
from playwright.sync_api import sync_playwright

BASE = f"http://127.0.0.1:{int(sys.argv[1]) if len(sys.argv) > 1 else 8000}"
OUTPUT = Path(sys.argv[2]) if len(sys.argv) > 2 else None


def capture(page, name):
    if OUTPUT:
        page.evaluate("Promise.all([...document.querySelectorAll('dialog')].flatMap(d => d.getAnimations()).map(a => a.finished.catch(() => {})))")
        page.screenshot(path=OUTPUT / f"{name}.png")


def fresh(browser, width, height, errors):
    context = browser.new_context(viewport={"width": width, "height": height})
    page = context.new_page()
    page.set_default_timeout(5000)
    cdp = context.new_cdp_session(page)
    cdp.send("Network.enable")
    cdp.send("Network.setCacheDisabled", {"cacheDisabled": True})
    page.on("console", lambda msg: errors.append(msg.text) if msg.type == "error" else None)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("response", lambda r: errors.append(r.url) if r.status >= 400 else None)
    return page


def check_layout(page):
    assert page.evaluate("""() => [...document.querySelectorAll(
        'html, body, nav, .actions, .tools, main, .scroll, article'
    )].every(el => el.scrollWidth <= el.clientWidth + 1)"""), page.url


def cold(page, scene, lang, theme):
    responses = []
    page.on("response", lambda response: responses.append(response))
    page.goto(f"{BASE}/try/?scene={scene}&lang={lang}&theme={theme}")
    page.wait_for_selector(".tile")
    page.wait_for_function("""() => [...document.querySelectorAll('.cover')].every(el =>
      el.getBoundingClientRect().top >= innerHeight || el.querySelector('img')?.naturalWidth > 0)""")
    page.wait_for_load_state("networkidle")
    assert page.locator("html").get_attribute("lang") == lang
    assert page.locator("html.dark").count() == int(theme == "dark")
    assert page.locator(".tile").count() == {"all": 77, "gallery": 63, "article": 14}[scene]
    check_layout(page)
    urls = [r.url.removeprefix(BASE) for r in responses]
    assert all(url.startswith(("/try/", "/site.", "/media/fullfold.webp")) and
               not any(x in url for x in (".wasm", ".ttf", "manifest.json", "/reading/"))
               for url in urls), urls
    size = sum(len(r.body()) for r in responses)
    key = f"{page.viewport_size['width']}-{scene}-{lang}-{theme}"
    print(f"cold {key}: {size} B, {len(urls)} responses, {sum('/thumbs/' in u for u in urls)} previews")
    assert size <= 650_000
    capture(page, key)


def interact(page):
    click = page.click
    esc = lambda: page.keyboard.press("Escape")
    width = page.viewport_size["width"]
    click("#theme")
    click("#lang")
    click('[data-kind=image]')
    page.fill("#search", "cobalt")
    assert 0 < page.locator(".tile").count() < 63
    page.fill("#search", "钴蓝")
    assert 0 < page.locator(".tile").count() < 63
    click("#reset")
    click("#colors button:nth-child(6)")
    assert 0 < page.locator(".tile").count() < 63
    click("#colors button:nth-child(6)")
    assert page.locator(".tile").count() == 63
    click("#tags")
    click("#popup button")
    assert 0 < page.locator(".tile").count() < 63
    click("#reset")
    page.fill("#search", "not-an-existing-card")
    assert page.is_visible("#empty")
    click("#reset")
    click(".tile", button="right")
    page.keyboard.press("ArrowDown")
    esc()
    assert page.is_visible(".tile:focus") and not page.is_visible("#popup[open]")
    click(".tile", button="right")
    click("#popup button")
    page.wait_for_function("document.querySelector('#photo img')?.naturalWidth > 0")
    check_layout(page)
    capture(page, f"{width}-image")
    esc()
    assert page.is_visible(".tile:focus")
    click('[data-kind=article]')
    click(".clip")
    page.wait_for_selector("#text p")
    page.wait_for_timeout(250)
    check_layout(page)
    p = page.locator("#text p").first.bounding_box()
    page.mouse.move(p["x"] + 1, p["y"] + 14)
    page.mouse.down()
    page.mouse.move(p["x"] + 145, p["y"] + 14, steps=12)
    page.mouse.up()
    click("#marker")
    quote = page.locator("mark").first.text_content()
    assert quote
    capture(page, f"{width}-highlight")
    esc()
    click(".clip")
    page.wait_for_selector("mark")
    assert page.locator("mark").first.text_content() == quote
    click("mark")
    esc()
    assert page.is_visible("#detail[open]") and not page.is_visible("#marker")
    click("mark")
    click("#marker")
    assert not page.locator("mark").count()
    # A multi-block range must survive markup boundaries and clear as one mark.
    second = page.locator("#text p").nth(1).bounding_box()
    page.mouse.move(p["x"] + 4, p["y"] + 14)
    page.mouse.down()
    page.mouse.move(second["x"] + 70, second["y"] + 14, steps=12)
    page.mouse.up()
    click("#marker")
    assert page.locator("mark").count() >= 2
    click("mark")
    click("#marker")
    assert not page.locator("mark").count()
    esc()
    assert page.is_visible(".clip:focus") and page.locator(".tile").count() == 14
    print(f"interaction {width}: theme, language, search, colors, tags, context menu, image, highlight/reopen/remove, focus and Esc OK")


def landing(page):
    page.goto(BASE + "/")
    page.locator("[data-try]").first.click()
    if page.viewport_size["width"] == 390:
        page.wait_for_url("**/try/?*")
        page.wait_for_selector(".tile")
        check_layout(page)
        print("mobile landing -> /try/ OK")
        return
    page.wait_for_selector("#screen.active iframe")
    frame = page.frame_locator("#screen iframe")
    frame.locator(".tile").first.wait_for()
    page.click("#views button:nth-child(2)")
    frame.locator('[data-kind=article][aria-pressed=true]').wait_for()
    page.click("#lang")
    frame.locator("html[lang=en]").wait_for()
    frame.locator("#theme").click()
    page.wait_for_selector("html.dark")
    page.wait_for_timeout(400)
    capture(page, "embedded")
    page.click("#expand")
    frame.locator(".actions a").click()
    page.wait_for_url("**/#download")
    assert not page.locator("#stage.wideview").count()
    page.wait_for_function("""() => {
      const rect = document.querySelector('#download').getBoundingClientRect();
      return rect.top < innerHeight / 2 && rect.bottom > 0;
    }""")
    page.click("#leave")
    assert not page.locator("#screen iframe").count()
    print("desktop landing -> /try/ iframe, scene, locale, theme, expanded download, exit OK")


def main():
    errors = []
    with sync_playwright() as pw:
        browser = pw.chromium.launch()
        print("Chromium", browser.version)
        for width, height in [(1440, 900), (390, 844), (1920, 1080), (3840, 2160)]:
            for scene, lang, theme in [
                ("all", "zh-CN", "light"), ("gallery", "en", "dark"),
                ("article", "zh-CN", "dark"), ("article", "en", "light"),
            ]:
                page = fresh(browser, width, height, errors)
                cold(page, scene, lang, theme)
                if scene == "all" and width in (390, 1440):
                    interact(page)
                page.context.close()
            if width in (390, 1440):
                page = fresh(browser, width, height, errors)
                landing(page)
                page.context.close()
        browser.close()
    assert not errors, errors
    print("0 console errors, page errors or HTTP errors")


if __name__ == "__main__":
    main()
