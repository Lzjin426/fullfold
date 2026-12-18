/**
 * 购物商品模板提取：只从结构化商品数据与页面可见商品详情出发，
 * 保留主图、选中款式、剪藏时页面价与原页价格条件；证据不足返回 `null`。
 */
import {
  blockText,
  clampText,
  classIdHint,
  cleanText,
  closestNoise,
  collectProseBlocks,
  elementText,
  findMainHeading,
  getMeta,
  isDecorativeImage,
  isElementHidden,
  pageTitleText,
  pushTemplateImage,
  pushTemplateImageUrl,
  queryAllSafe,
  siteLine,
  tagOf,
} from './dom';
import {
  MAX_TEMPLATE_FIELDS,
  MAX_TEMPLATE_PRICE_CONDITIONS,
  type ProductTemplate,
  type TemplateField,
  type TemplateImage,
} from './types';

const PRICE_TOKEN_RE =
  /(?:(?:US\$|CA\$|AU\$|HK\$|NZ\$|R\$|S\$|kr\s*)(?:\s?\d{1,3}(?:[,\s]\d{3})*(?:\.\d+)?)|(?:[¥￥$£€₩₹])\s?\d{1,3}(?:[,\s]\d{3})*(?:\.\d+)?|\b(?:USD|EUR|GBP|CNY|RMB|JPY|CAD|AUD|HKD|SGD|CHF|INR|KRW|NZD)\s?\d{1,3}(?:[,\s]\d{3})*(?:\.\d+)?|\d{1,3}(?:[,\s]\d{3})*(?:\.\d+)?\s?(?:USD|EUR|GBP|CNY|RMB|JPY|CAD|AUD|HKD|SGD|CHF|INR|KRW|NZD|元|美元|欧元|英镑|日元))/i;
/** 普通价格注记里的货币符号金额或已知币种代码（大小写不敏感，不把任意三字母当币种）。 */
const PRICE_OR_CURRENCY_RE =
  /(?:[¥￥$£€₩₹]\s?\d|\b(?:USD|EUR|GBP|CNY|RMB|JPY|CAD|AUD|HKD|SGD|CHF|INR|KRW|NZD)\b)/i;

const ACTION_TEXT_RE =
  /(?:add\s*(?:to\s*)?(?:cart|basket|bag|trolley)|buy\s*now|purchase\s*now|加入购物车|加入购物袋|加入购物篮|立即购买|立即抢购|马上抢|现在购买|去购买)/i;

const PLACEHOLDER_OPTION_RE = /^(?:select|choose|please\s+(?:select|choose)|--+|—+|…+|请选择|选择|请选择.*|暂无)$/i;
const NON_VARIANT_NAME_RE =
  /(?:country|currency|language|lang|sort|order|orderby|quantity|qty|count|perpage|page|search|keyword|region|shipping|zone)/i;
const RELATED_HINT_RE =
  /(?:related|recommend|upsell|cross[-_\s]?sell|recently|may[-_\s]?like|you[-_\s]?may|similar[-_\s]?products?|products?[-_\s]?grid|product[-_\s]?card|product[-_\s]?item|widget|compar(?:e|ison|ing)|side[-_\s]?by[-_\s]?side|footer|sidebar|share|social)/i;
const PRICE_CONDITION_HINT_RE =
  /(?:coupon|promo|promotion|discount|offer|price[-_\s]?(?:note|condition|break|breaks|tier|tiers|table|list)|condition|tax|vat|shipping[-_\s]?note|volume|bulk|tier|quantity|qty|优惠|折扣|满减|券|价格条件|税金|税费|运费说明|阶梯价?|数量|批量)/i;
const PRICE_CONDITION_TEXT_RE =
  /(?:coupon|promo|discount|tax|vat|shipping|volume|bulk|tier|quantity|wholesale|retail\s+price|优惠|折扣|满减|券|包邮|运费|税|条件|会员|领券|立减|阶梯|数量|批发)/i;
const OLD_PRICE_HINT_RE = /(?:old[-_\s]?price|was[-_\s]?price|price[-_\s]?was|compare[-_\s]?at|line[-_\s]?through|strike|原价|划线价)/i;

interface ProductFacts {
  name: string;
  brand: string;
  images: string[];
  offers: Array<{ amount: number | null; rawPrice: string; currency: string }>;
  additionalProperties: TemplateField[];
}

interface CollectedFields {
  fields: TemplateField[];
  overflow: boolean;
}

function typeIsProduct(value: unknown): boolean {
  const values = Array.isArray(value) ? value : [value];
  return values.some((item) => {
    if (typeof item !== 'string') return false;
    const tail = item.split(/[/:#]/).pop() ?? item;
    return /^Product(?:Group)?$/i.test(tail.trim());
  });
}

function offerPrice(offer: Record<string, unknown>): { rawPrice: string; currency: string } {
  const candidate = offer.price ?? (offer.priceSpecification as Record<string, unknown> | undefined)?.price;
  const raw = typeof candidate === 'number' ? String(candidate) : cleanText(typeof candidate === 'string' ? candidate : '');
  const spec = offer.priceSpecification as Record<string, unknown> | undefined;
  const currency = cleanText(
    String(offer.priceCurrency ?? spec?.priceCurrency ?? offer.currency ?? ''),
  ).toUpperCase();
  return { rawPrice: raw, currency };
}

function numericPriceValue(raw: string): number | null {
  const normalized = raw.replace(/[^\d.,-]/g, '').replace(/,/g, '');
  if (!normalized) return null;
  const value = Number.parseFloat(normalized);
  return Number.isFinite(value) ? value : null;
}

function extractOffers(offers: unknown): Array<{ amount: number | null; rawPrice: string; currency: string }> {
  const list = Array.isArray(offers) ? offers : offers ? [offers] : [];
  const out: Array<{ amount: number | null; rawPrice: string; currency: string }> = [];
  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    const record = item as Record<string, unknown>;
    const { rawPrice, currency } = offerPrice(record);
    if (!rawPrice) continue;
    out.push({ amount: numericPriceValue(rawPrice), rawPrice, currency });
  }
  return out;
}

function productValues(value: unknown): string[] {
  if (typeof value === 'string') return [cleanText(value)];
  if (typeof value === 'number') return [String(value)];
  if (Array.isArray(value)) return value.flatMap((item) => productValues(item));
  if (value && typeof value === 'object') {
    const record = value as Record<string, unknown>;
    return productValues(record.url ?? record.contentUrl ?? record['@id'] ?? '');
  }
  return [];
}

function walkJsonLd(value: unknown, out: Record<string, unknown>[]): void {
  if (Array.isArray(value)) {
    for (const item of value) walkJsonLd(item, out);
    return;
  }
  if (!value || typeof value !== 'object') return;
  const record = value as Record<string, unknown>;
  if (typeIsProduct(record['@type'])) out.push(record);
  if ('@graph' in record) walkJsonLd(record['@graph'], out);
  for (const [key, child] of Object.entries(record)) {
    if (key === '@graph') continue;
    if (Array.isArray(child) || (child && typeof child === 'object')) {
      // 只深入可能承载嵌套 Product 的容器，避免把 Offer 等对象里的普通数组反复扫一遍。
      if (key === 'mainEntity' || key === 'mainEntityOfPage' || key === 'itemListElement' || key === '@graph') {
        walkJsonLd(child, out);
      }
    }
  }
}

function collectProductNodes(doc: Document): Record<string, unknown>[] {
  const out: Record<string, unknown>[] = [];
  for (const script of queryAllSafe(doc, 'script')) {
    const type = (script.getAttribute('type') ?? '').toLowerCase();
    if (!type.includes('ld+json')) continue;
    const raw = (script.textContent ?? '').trim().replace(/^<!--\s*/, '').replace(/\s*-->$/, '');
    if (!raw) continue;
    try {
      walkJsonLd(JSON.parse(raw), out);
    } catch {
      // 非法 JSON-LD 直接忽略，交给后续结构与可见文本证据。
    }
  }
  return out;
}

function nodeFacts(node: Record<string, unknown>): ProductFacts {
  const brandRaw = node.brand;
  let brand = '';
  if (typeof brandRaw === 'string') brand = cleanText(brandRaw);
  else if (brandRaw && typeof brandRaw === 'object') {
    brand = cleanText(String((brandRaw as Record<string, unknown>).name ?? ''));
  }
  const props: TemplateField[] = [];
  const rawProps = node.additionalProperty;
  const list = Array.isArray(rawProps) ? rawProps : rawProps ? [rawProps] : [];
  for (const item of list) {
    if (!item || typeof item !== 'object') continue;
    const record = item as Record<string, unknown>;
    const label = cleanText(String(record.name ?? ''));
    const value = cleanText(
      typeof record.value === 'string' || typeof record.value === 'number' ? String(record.value) : '',
    );
    if (label && value && label.length <= 40 && value.length <= 200) {
      props.push({ label, value });
    }
  }
  return {
    name: cleanText(typeof node.name === 'string' ? node.name : ''),
    brand,
    images: productValues(node.image),
    offers: extractOffers(node.offers),
    additionalProperties: props,
  };
}

function normalizedNameKey(value: string): string {
  return cleanText(value).toLowerCase().replace(/[\s\-_·:：,，.。/\\|()（）【】\[\]'"]+/g, '');
}

function extractPriceDisplay(raw: string): { display: string; numeric: number | null } {
  const text = cleanText(raw);
  if (!text || text.length > 160) return { display: '', numeric: null };
  const matches = Array.from(text.matchAll(new RegExp(PRICE_TOKEN_RE.source, 'gi')));
  if (matches.length === 0) return { display: '', numeric: null };
  const matched = cleanText(matches[0][0]);
  const numeric = numericPriceValue(matched);
  return { display: matched, numeric };
}

function displayFromAmount(rawPrice: string, currency: string): string {
  const amount = numericPriceValue(rawPrice);
  if (amount === null) return '';
  const decimals = rawPrice.includes('.') ? 2 : 0;
  const formatted = amount.toFixed(decimals);
  const code = currency.toUpperCase();
  const symbols: Record<string, string> = {
    USD: '$',
    EUR: '€',
    GBP: '£',
    CNY: '¥',
    RMB: '¥',
    JPY: '¥',
    CAD: 'CA$',
    AUD: 'AU$',
    HKD: 'HK$',
    SGD: 'S$',
    KRW: '₩',
    INR: '₹',
  };
  const symbol = symbols[code];
  if (symbol) return `${symbol}${formatted}`;
  return code ? `${code} ${formatted}` : formatted;
}

function inferCurrency(display: string, known: string, rawText = ''): string {
  if (known.trim()) return known.trim().toUpperCase();
  const text = `${display} ${rawText}`.toUpperCase();
  if (text.includes('US$') || text.includes('USD')) return 'USD';
  if (text.includes('CA$') || text.includes('CAD')) return 'CAD';
  if (text.includes('AU$') || text.includes('AUD')) return 'AUD';
  if (text.includes('HK$') || text.includes('HKD')) return 'HKD';
  if (text.includes('£') || text.includes('GBP')) return 'GBP';
  if (text.includes('€') || text.includes('EUR')) return 'EUR';
  if (text.includes('¥') || text.includes('￥') || text.includes('CNY') || text.includes('RMB')) return 'CNY';
  if (text.includes('JPY') || text.includes('日元')) return 'JPY';
  return '';
}

function isRelatedContext(el: Element, scope: Element): boolean {
  let cur: Element | null = el;
  while (cur && cur !== scope.parentElement) {
    // 当前商品范围本身不是“推荐上下文”；只看它内部嵌套的推荐/对比等区域。
    if (cur === scope) break;
    const hint = classIdHint(cur);
    if (RELATED_HINT_RE.test(hint) && !/(?:gallery|product[-_\s]?images?|main[-_\s]?image|primary[-_\s]?image)/i.test(hint)) {
      return true;
    }
    cur = cur.parentElement;
  }
  return false;
}

function hasProductAction(scope: Element): boolean {
  for (const el of queryAllSafe(scope, 'button, input[type="submit"], input[type="button"], a, [role="button"]')) {
    if (isElementHidden(el) || closestNoise(el)) continue;
    const text = tagOf(el) === 'input' ? cleanText(el.getAttribute('value')) : elementText(el);
    if (ACTION_TEXT_RE.test(text)) return true;
  }
  for (const form of queryAllSafe(scope, 'form')) {
    if (isElementHidden(form)) continue;
    const hint = `${form.getAttribute('action') ?? ''} ${form.getAttribute('id') ?? ''} ${form.getAttribute('name') ?? ''} ${form.getAttribute('class') ?? ''}`;
    if (/(?:cart|basket|bag|checkout)/i.test(hint) && form.querySelector('button, input[type="submit"], input[type="button"]')) {
      return true;
    }
  }
  return false;
}

function countProductActions(scope: Element): number {
  let count = 0;
  for (const el of queryAllSafe(scope, 'button, input[type="submit"], input[type="button"], a, [role="button"]')) {
    if (isElementHidden(el) || closestNoise(el) || isRelatedContext(el, scope)) continue;
    const text = tagOf(el) === 'input' ? cleanText(el.getAttribute('value')) : elementText(el);
    if (ACTION_TEXT_RE.test(text)) count += 1;
    if (count > 6) return count;
  }
  return count;
}

interface PriceCandidate {
  display: string;
  numeric: number | null;
  element: Element;
  score: number;
  currency: string;
  matchesTarget: boolean;
}

function collectPriceCandidates(scope: Element, targetAmounts: number[]): PriceCandidate[] {
  const seen = new Set<Element>();
  const out: PriceCandidate[] = [];
  const selector =
    '[itemprop="price"], [data-price], [data-product-price], [class*="price" i], [id*="price" i], [data-testid*="price" i]';
  let order = 0;
  for (const el of queryAllSafe(scope, selector)) {
    if (seen.has(el)) continue;
    seen.add(el);
    if (isElementHidden(el) || closestNoise(el) || isRelatedContext(el, scope)) continue;
    if (el.querySelector(selector) && elementText(el).length > 80) continue;
    const hint = classIdHint(el);
    const rawText = tagOf(el) === 'meta' ? cleanText(el.getAttribute('content')) : elementText(el);
    const content = cleanText(el.getAttribute('content')) || cleanText(el.getAttribute('data-price'));
    const raw = rawText || (tagOf(el) === 'meta' ? '' : content);
    const { display, numeric } = extractPriceDisplay(raw);
    if (!display || display.length > 48) continue;
    if (/[<>{}]/.test(display)) continue;
    let score = 0;
    const matchesTarget = targetAmounts.some(
      (target) => numeric !== null && Math.abs(target - numeric) < 0.005,
    );
    if (el.getAttribute('itemprop') === 'price') score += 900;
    if (matchesTarget) score += 5000;
    if (OLD_PRICE_HINT_RE.test(hint) || el.closest('del, s, strike')) score -= 600;
    if (/[¥￥$£€₩₹]|USD|EUR|GBP|CNY|RMB|JPY|CAD|AUD|HKD/i.test(display)) score += 50;
    score -= display.length * 2;
    score -= Math.min(order, 1000) * 0.02;
    order += 1;
    const knownCurrency = cleanText(
      el.getAttribute('data-currency') || el.getAttribute('currency') || '',
    ).toUpperCase();
    out.push({
      display,
      numeric,
      element: el,
      score,
      currency: inferCurrency(display, knownCurrency, raw),
      matchesTarget,
    });
  }
  out.sort((a, b) => b.score - a.score);
  return out;
}

function findProductScope(doc: Document, headingEl: Element | null): Element {
  if (!headingEl) {
    return doc.querySelector('main') ?? doc.querySelector('article') ?? doc.body;
  }
  let cur = headingEl.parentElement;
  let contentFallback: Element | null = null;
  while (cur && tagOf(cur) !== 'body') {
    const hint = classIdHint(cur);
    const containsPrice = collectPriceCandidates(cur, []).length > 0;
    const action = hasProductAction(cur);
    if (containsPrice || action) {
      if (/(?:^|[-_\s])(?:product|item|pdp|detail|goods|commodity|sku)(?:[-_\s]|$)/i.test(hint)) {
        return cur;
      }
      if (/(?:^|[-_\s])(?:main|content|contents)(?:[-_\s]|$)/i.test(hint)) {
        return cur;
      }
      if (!contentFallback && containsPrice && action) contentFallback = cur;
      if (cur.matches('main, article, [role="main"], [itemtype*="Product" i]')) {
        return contentFallback && cur.matches('article, main, [role="main"]') ? contentFallback : cur;
      }
    }
    if (cur.matches('main, article, [role="main"]')) {
      return contentFallback ?? cur;
    }
    cur = cur.parentElement;
  }
  return contentFallback ?? doc.querySelector('main') ?? doc.querySelector('article') ?? doc.body;
}

function controlLabelText(control: Element, doc: Document): string {
  const ariaLabelledBy = cleanText(control.getAttribute('aria-labelledby'));
  if (ariaLabelledBy) {
    const parts = ariaLabelledBy
      .split(/\s+/)
      .map((id) => elementText(doc.getElementById(id)))
      .filter(Boolean);
    if (parts.length > 0) return cleanText(parts.join(' '));
  }
  const aria = cleanText(control.getAttribute('aria-label'));
  if (aria) return aria;
  const id = control.getAttribute('id') ?? '';
  if (id) {
    for (const label of queryAllSafe(doc, 'label')) {
      if (label.getAttribute('for') !== id) continue;
      const text = labelTextWithoutControl(label, control);
      if (text) return text;
    }
  }
  const wrapping = control.closest('label');
  if (wrapping) {
    const text = labelTextWithoutControl(wrapping, control);
    if (text) return text;
  }
  return '';
}

function labelTextWithoutControl(label: Element, control: Element): string {
  let out = '';
  const visitChildren = (node: Node): void => {
    for (const child of Array.from(node.childNodes)) visit(child);
  };
  const visit = (node: Node): void => {
    if (node === control) return;
    if (node.nodeType === 3) {
      out += ` ${node.nodeValue ?? ''}`;
      return;
    }
    if (node.nodeType !== 1) return;
    const el = node as Element;
    if (el.contains(control)) {
      visitChildren(el);
      return;
    }
    const tag = tagOf(el);
    if (tag === 'select' || tag === 'option' || tag === 'textarea') return;
    visitChildren(el);
  };
  visitChildren(label);
  return cleanText(out);
}

function selectedOptionText(select: HTMLSelectElement): string {
  const options = Array.from(select.options);
  const selected = options.filter((option) => option.selected || option.hasAttribute('selected'));
  const chosen = selected.length > 0 ? selected : options.slice(0, 1);
  if (chosen.length === 0) return '';
  if (chosen.length > 1) {
    return chosen
      .map((option) => cleanText(option.textContent) || cleanText(option.value))
      .filter(Boolean)
      .join(' / ');
  }
  const option = chosen[0];
  if ((option.getAttribute('value') ?? '') === '' && !cleanText(option.textContent)) return '';
  const text = cleanText(option.textContent) || cleanText(option.getAttribute('value'));
  if (!text || PLACEHOLDER_OPTION_RE.test(text) || PLACEHOLDER_OPTION_RE.test(cleanText(option.getAttribute('value')))) {
    return '';
  }
  return text;
}

function fieldsetLabelFor(el: Element): string {
  const fieldset = el.closest('fieldset');
  if (!fieldset) return '';
  for (const child of Array.from(fieldset.children)) {
    if (tagOf(child) === 'legend') {
      const text = elementText(child);
      if (text) return text;
    }
  }
  return '';
}

function radioGroupLabel(radio: HTMLInputElement, doc: Document): string {
  const legend = fieldsetLabelFor(radio);
  if (legend) return legend;
  const group = radio.closest('[role="radiogroup"]');
  if (group) {
    const aria = cleanText(group.getAttribute('aria-label'));
    if (aria) return aria;
    const labelledBy = cleanText(group.getAttribute('aria-labelledby'));
    if (labelledBy) {
      const text = cleanText(
        labelledBy
          .split(/\s+/)
          .map((id) => elementText(doc.getElementById(id)))
          .filter(Boolean)
          .join(' '),
      );
      if (text) return text;
    }
  }
  const name = cleanText(radio.getAttribute('name'));
  if (name && !/^(?:option|choice|variant|radio|product[-_]?option[-_]?\d+)$/i.test(name)) {
    // 字段名本身是页面原始属性时保留，不凭空翻译。
    return name;
  }
  const parent = radio.parentElement?.parentElement;
  if (parent && radio.parentElement) {
    const labelLike = Array.from(parent.children).find(
      (child) =>
        child !== radio.parentElement &&
        /(?:label|caption|title|subtitle|name)/i.test(classIdHint(child)) &&
        !child.querySelector('input'),
    );
    if (labelLike) {
      const text = elementText(labelLike);
      if (text && text.length <= 40) return text;
    }
  }
  return '';
}

function collectSelectedVariants(scope: Element, doc: Document): CollectedFields {
  const out: TemplateField[] = [];
  const seen = new Set<string>();
  let overflow = false;
  const push = (label: string, value: string): void => {
    if (overflow) return;
    const l = cleanText(label);
    const v = cleanText(value);
    if (!v || v.length > 160) return;
    const key = `${l.toLowerCase()}\u0000${v.toLowerCase()}`;
    if (seen.has(key)) return;
    if (out.length >= MAX_TEMPLATE_FIELDS) {
      overflow = true;
      return;
    }
    seen.add(key);
    out.push(l ? { label: l, value: v } : { label: v, value: v });
  };

  const controls = queryAllSafe(scope, 'select, input[type="radio"], input[type="checkbox"]');
  const handledRadioGroups = new Set<string>();
  for (const control of controls) {
    if (overflow) break;
    if (isElementHidden(control) || closestNoise(control) || isRelatedContext(control, scope)) continue;
    const tag = tagOf(control);
    const inputType = (control.getAttribute('type') ?? '').toLowerCase();
    const name = cleanText(control.getAttribute('name') || control.getAttribute('id'));
    if (tag === 'select') {
      const select = control as HTMLSelectElement;
      if (NON_VARIANT_NAME_RE.test(name)) continue;
      const hint = `${classIdHint(select)} ${name}`;
      if (/(?:country|currency|language|sort|order|quantity|qty|perpage)/i.test(hint)) continue;
      const value = selectedOptionText(select);
      if (!value) continue;
      const label =
        controlLabelText(select, doc) ||
        cleanText(select.getAttribute('data-label') || select.getAttribute('title'));
      if (!label) continue;
      push(label, value);
      continue;
    }
    if (inputType === 'radio') {
      const radio = control as HTMLInputElement;
      const groupKey = name || `anon-${handledRadioGroups.size}`;
      if (handledRadioGroups.has(groupKey)) continue;
      const groupRadios = Array.from(scope.querySelectorAll('input[type="radio"]')).filter((el) => {
        if ((el.getAttribute('name') ?? '') === (radio.getAttribute('name') ?? '')) {
          return (el.getAttribute('name') ?? '') !== '';
        }
        return el === radio;
      });
      handledRadioGroups.add(groupKey);
      const checked = groupRadios.find(
        (el) => (el as HTMLInputElement).checked || el.hasAttribute('checked'),
      ) as HTMLInputElement | undefined;
      if (!checked) continue;
      const optionLabel =
        labelTextWithoutControl(checked.closest('label') ?? checked, checked) ||
        controlLabelText(checked, doc) ||
        cleanText(checked.getAttribute('value'));
      if (!optionLabel) continue;
      const groupLabel = radioGroupLabel(checked, doc);
      if (groupLabel) push(groupLabel, optionLabel);
      else push(optionLabel, optionLabel);
      continue;
    }
    if (inputType === 'checkbox') {
      const checkbox = control as HTMLInputElement;
      if (!(checkbox.checked || checkbox.hasAttribute('checked'))) continue;
      const optionLabel =
        labelTextWithoutControl(checkbox.closest('label') ?? checkbox, checkbox) ||
        controlLabelText(checkbox, doc);
      if (!optionLabel || /(?:privacy|terms|newsletter|agree|订阅|隐私|条款)/i.test(optionLabel)) continue;
      const groupLabel = fieldsetLabelFor(checkbox);
      if (groupLabel) push(groupLabel, optionLabel);
      else if (name && !/^(?:option|choice|variant|checkbox)$/i.test(name)) push(name, optionLabel);
    }
  }
  return { fields: out, overflow };
}

function collectProductAttributesDetailed(
  scope: Element,
  extra: TemplateField[] = [],
): CollectedFields {
  const out: TemplateField[] = [];
  const seen = new Set<string>();
  let overflow = false;
  const skipLabel = /(?:price|tax|vat|coupon|discount|优惠|价格|税|运费|总价)/i;
  const push = (labelRaw: string, valueRaw: string): void => {
    if (overflow) return;
    const label = cleanText(labelRaw);
    const value = cleanText(valueRaw);
    if (!label || !value || label.length > 50 || value.length > 240) return;
    if (skipLabel.test(label)) return;
    const key = label.toLowerCase();
    if (seen.has(key)) return;
    if (out.length >= MAX_TEMPLATE_FIELDS) {
      overflow = true;
      return;
    }
    seen.add(key);
    out.push({ label, value });
  };
  for (const field of extra) {
    push(field.label, field.value);
    if (overflow) break;
  }
  for (const dl of queryAllSafe(scope, 'dl')) {
    if (overflow) break;
    if (isElementHidden(dl) || closestNoise(dl) || isRelatedContext(dl, scope)) continue;
    let currentLabel = '';
    for (const child of Array.from(dl.children)) {
      if (overflow) break;
      if (tagOf(child) === 'dt') {
        currentLabel = elementText(child);
      } else if (tagOf(child) === 'dd' && currentLabel) {
        push(currentLabel, elementText(child));
        currentLabel = '';
      }
    }
  }
  for (const table of queryAllSafe(scope, 'table')) {
    if (overflow) break;
    if (isElementHidden(table) || closestNoise(table) || isRelatedContext(table, scope)) continue;
    if (table.parentElement?.closest('table')) continue;
    if (table.querySelector('input, select, textarea, button, form, table')) continue;
    const tableHint = classIdHint(table);
    if (/(?:cart|pricing|price|stock|picture|gallery|tabs?|linkable|comparison|header|nav|menu|layout|footer|related)/i.test(tableHint)) {
      continue;
    }
    for (const row of queryAllSafe(table, 'tr')) {
      if (overflow) break;
      if (row.closest('table') !== table) continue;
      const cells = Array.from(row.children).filter((child) => ['td', 'th'].includes(tagOf(child)));
      if (cells.length !== 2) continue;
      if (cells.every((cell) => tagOf(cell) === 'th')) continue;
      if (cells.some((cell) => cell.querySelector('a, button, input, select, textarea'))) continue;
      const label = elementText(cells[0]);
      const value = elementText(cells[1]);
      if (!/[A-Za-z\u3400-\u9fff]/.test(label)) continue;
      if (!value || value.length > 160) continue;
      push(label, value);
    }
  }
  return { fields: out, overflow };
}

export function collectProductAttributes(
  scope: Element,
  extra: TemplateField[] = [],
): TemplateField[] {
  return collectProductAttributesDetailed(scope, extra).fields;
}

function collectPriceConditions(scope: Element): { conditions: string[]; overflow: boolean } {
  const out: string[] = [];
  const seen = new Set<string>();
  let overflow = false;
  const addText = (raw: string): void => {
    if (overflow) return;
    const text = cleanText(raw);
    if (text.length < 3 || text.length > 1200) return;
    if (seen.has(text)) return;
    if (out.length >= MAX_TEMPLATE_PRICE_CONDITIONS) {
      overflow = true;
      return;
    }
    seen.add(text);
    out.push(text);
  };
  const collectTableRows = (table: Element): string[] => {
    if (isElementHidden(table) || closestNoise(table) || isRelatedContext(table, scope)) return [];
    const outRows: string[] = [];
    const rows = Array.from(table.querySelectorAll('tr')).filter((row) => row.closest('table') === table);
    for (const row of rows) {
      if (overflow) break;
      const cells = Array.from(row.children)
        .filter((cell) => ['td', 'th'].includes(tagOf(cell)))
        .map((cell) => cleanText(elementText(cell)))
        .filter(Boolean);
      if (cells.length === 0) continue;
      outRows.push(cells.join(' · '));
    }
    return outRows;
  };
  const collectContainer = (el: Element, allowTableRows: boolean, keepAny: boolean): void => {
    if (overflow) return;
    const texts: string[] = [];
    if (allowTableRows) {
      if (tagOf(el) === 'table') texts.push(...collectTableRows(el));
      for (const table of queryAllSafe(el, 'table')) {
        texts.push(...collectTableRows(table));
        if (overflow) break;
      }
    }
    if (!overflow && tagOf(el) !== 'table' && !el.querySelector('table')) {
      const blocks = collectProseBlocks(el);
      if (blocks.length === 0) {
        const text = blockText(el);
        if (text) texts.push(text);
      } else {
        texts.push(...blocks);
      }
    }
    for (const text of texts) {
      if (overflow) return;
      if (!keepAny && !PRICE_CONDITION_TEXT_RE.test(text) && !PRICE_OR_CURRENCY_RE.test(text)) {
        continue;
      }
      addText(text);
    }
  };
  for (const details of queryAllSafe(scope, 'details')) {
    if (overflow) break;
    if (isElementHidden(details) || closestNoise(details) || isRelatedContext(details, scope)) continue;
    const summaryEl = details.querySelector(':scope > summary');
    const summary = elementText(summaryEl);
    const hint = `${classIdHint(details)} ${summary}`;
    const bodyText = blockText(details);
    if (!PRICE_CONDITION_HINT_RE.test(hint) && !PRICE_CONDITION_TEXT_RE.test(bodyText)) continue;
    const children = Array.from(details.children).filter((child) => child !== summaryEl);
    for (const child of children) {
      collectContainer(child, true, true);
      if (overflow) break;
    }
  }
  // 原页价格/优惠容器：阶梯价表、数量条件、库存价说明等，仅取当前商品范围内且最外层命中的容器。
  const candidates = queryAllSafe(
    scope,
    'p, li, div, span, small, aside, section, ul, ol, table, dl',
  );
  for (const el of candidates) {
    if (overflow) break;
    if (isElementHidden(el) || closestNoise(el) || isRelatedContext(el, scope)) continue;
    if (el.closest('details')) continue;
    if (!PRICE_CONDITION_HINT_RE.test(classIdHint(el))) continue;
    let nested = false;
    let ancestor: Element | null = el.parentElement;
    while (ancestor && ancestor !== scope.parentElement) {
      if (PRICE_CONDITION_HINT_RE.test(classIdHint(ancestor))) {
        nested = true;
        break;
      }
      if (ancestor === scope) break;
      ancestor = ancestor.parentElement;
    }
    if (nested) continue;
    const keepAny = tagOf(el) === 'table' || Boolean(el.querySelector('table'));
    collectContainer(el, true, keepAny);
  }
  return { conditions: out, overflow };
}

function isGalleryThumbnailOrVideoCover(img: Element): boolean {
  if (img.closest('[role="tab"]')) return true;
  if (img.closest('lite-youtube, [data-type="youtube"]')) return true;
  const link = img.closest('a[href]');
  if (link && /(?:youtube\.com|youtu\.be|vimeo\.com)/i.test(link.getAttribute('href') ?? '')) {
    return true;
  }
  return false;
}

function collectDomProductImages(
  scope: Element,
  baseUrl: string,
  out: TemplateImage[],
  seen: Set<string>,
): boolean {
  for (const img of queryAllSafe(scope, 'img, [itemprop="image"]')) {
    if (tagOf(img) !== 'img') continue;
    if (isElementHidden(img) || closestNoise(img) || isRelatedContext(img, scope)) continue;
    if (isDecorativeImage(img) || isGalleryThumbnailOrVideoCover(img)) continue;
    if (pushTemplateImage(out, seen, img, baseUrl) === 'overflow') return true;
  }
  return false;
}

function findOuterProductScope(doc: Document, headingEl: Element | null): Element {
  if (!headingEl) return doc.querySelector('main') ?? doc.querySelector('article') ?? doc.body;
  return headingEl.closest('article, main, [role="main"]') ?? doc.querySelector('main') ?? doc.querySelector('article') ?? doc.body;
}

function imgInsideGalleryHint(img: Element, outer: Element): boolean {
  let cur: Element | null = img;
  while (cur) {
    const hint = classIdHint(cur);
    if (/(?:gallery|product[-_\s]?images?|main[-_\s]?image|primary[-_\s]?image|hero[-_\s]?image)/i.test(hint)) return true;
    if (cur === outer) break;
    cur = cur.parentElement;
  }
  return img.getAttribute('itemprop') === 'image';
}

function collectOuterProductImages(
  outer: Element,
  scope: Element,
  baseUrl: string,
  out: TemplateImage[],
  seen: Set<string>,
): boolean {
  if (outer === scope) return false;
  const anyAlready = out.length > 0;
  for (const img of queryAllSafe(outer, 'img, [itemprop="image"]')) {
    if (tagOf(img) !== 'img') continue;
    if (isElementHidden(img) || closestNoise(img) || isRelatedContext(img, outer)) continue;
    if (isDecorativeImage(img) || isGalleryThumbnailOrVideoCover(img)) continue;
    // 已有结构化图片时只补商品图库里的图，避免把正文/推荐区的无关配图混进商品图集。
    if (anyAlready && !imgInsideGalleryHint(img, outer)) continue;
    if (pushTemplateImage(out, seen, img, baseUrl) === 'overflow') return true;
  }
  return false;
}

function findProductSubtitle(scope: Element, title: string, price: string): string {
  for (const el of queryAllSafe(
    scope,
    '[class*="subtitle" i], [class*="sub-title" i], [class*="variant-summary" i], [class*="selected-variant" i], [class*="options-summary" i]',
  )) {
    if (isElementHidden(el) || closestNoise(el)) continue;
    const text = elementText(el);
    if (!text || text.length > 180 || text === title || text === price) continue;
    if (text === elementText(el.parentElement)) continue;
    return text;
  }
  return '';
}

/**
 * 提取商品模板。
 *
 * 强证据：schema.org Product/ProductGroup 或 OpenGraph `og:type=product` + 价格；
 * 无结构化数据时仅在唯一主标题 + 可见价格 + 购买动作/购物车表单 + 商品图齐备时启用。
 */
export function extractProductTemplate(
  doc: Document,
  pageUrl: string,
): ProductTemplate | null {
  try {
    const nodes = collectProductNodes(doc);
    const heading = findMainHeading(doc);
    const fallbackTitle = pageTitleText(doc);
    const ogTitle = getMeta(doc, 'og:title');
    const ogType = getMeta(doc, 'og:type').toLowerCase();
    const isOgProduct = /(?:^|[\s,])product(?:$|[\s,.])/.test(ogType) || ogType === 'product';
    const ogPriceAmount = getMeta(doc, 'product:price:amount') || getMeta(doc, 'og:price:amount');
    const ogCurrency = (
      getMeta(doc, 'product:price:currency') || getMeta(doc, 'og:price:currency')
    ).toUpperCase();
    const factsList = nodes.map((node) => ({ node, facts: nodeFacts(node) }));
    let chosenFacts: ProductFacts | null = null;
    let structured = false;
    let identityClear = false;
    if (factsList.length > 0) {
      structured = true;
      const headingKey = normalizedNameKey(heading.text);
      const ogTitleKey = normalizedNameKey(ogTitle);
      let bestScore = -1;
      let bestFacts: ProductFacts | null = null;
      for (const { facts } of factsList) {
        const nameKey = normalizedNameKey(facts.name);
        let score = facts.name ? 5 : 0;
        if (facts.offers.some((offer) => offer.rawPrice)) score += 10;
        if (nameKey && headingKey && nameKey === headingKey) score += 100;
        else if (nameKey && headingKey && (headingKey.includes(nameKey) || nameKey.includes(headingKey))) score += 60;
        if (nameKey && ogTitleKey && nameKey === ogTitleKey) score += 80;
        else if (nameKey && ogTitleKey && (ogTitleKey.includes(nameKey) || nameKey.includes(ogTitleKey))) score += 40;
        if (facts.images.length > 0) score += 3;
        if (score > bestScore) {
          bestScore = score;
          bestFacts = facts;
        }
      }
      const distinctNames = new Set(
        factsList.map(({ facts }) => normalizedNameKey(facts.name)).filter(Boolean),
      );
      // 多个不同 Product 且没有一个对上页面主标题时，更像列表页而不是单个商品详情。
      if (distinctNames.size > 1 && bestScore < 60) {
        return null;
      }
      chosenFacts = bestFacts;
      identityClear =
        Boolean(chosenFacts?.name) &&
        (bestScore >= 60 || distinctNames.size === 1);
    }
    if (!structured && !isOgProduct) {
      // 纯 DOM 证据路径：必须同时具备主标题、购买动作与商品图；
      // 有可见价格按原逻辑，没有价格时还需规格/款式/条件等有效商品字段兜底，绝不猜价。
      if (!heading.el || !heading.text) return null;
      const scope = findProductScope(doc, heading.el);
      if (!hasProductAction(scope) || countProductActions(scope) > 6) return null;
      const candidates = collectPriceCandidates(scope, []);
      const images: TemplateImage[] = [];
      const seen = new Set<string>();
      let imageOverflow = false;
      const outerScope = findOuterProductScope(doc, heading.el);
      imageOverflow = collectDomProductImages(scope, pageUrl, images, seen);
      if (!imageOverflow) {
        imageOverflow = collectOuterProductImages(outerScope, scope, pageUrl, images, seen);
      }
      if (!imageOverflow && images.length === 0) {
        for (const raw of queryAllSafe(doc, 'meta')) {
          const prop = (raw.getAttribute('property') || raw.getAttribute('name') || '').toLowerCase();
          if (prop !== 'og:image') continue;
          if (pushTemplateImageUrl(images, seen, raw.getAttribute('content') ?? '', pageUrl) === 'overflow') {
            imageOverflow = true;
            break;
          }
        }
      }
      if (imageOverflow) return null;
      if (images.length === 0) return null;
      const selected = collectSelectedVariants(scope, doc);
      const attributes = collectProductAttributesDetailed(scope);
      const conditions = collectPriceConditions(scope);
      if (selected.overflow || attributes.overflow || conditions.overflow) return null;
      const chosen = candidates[0];
      const hasFields =
        selected.fields.length > 0 || attributes.fields.length > 0 || conditions.conditions.length > 0;
      if (!chosen && !hasFields) return null;
      const subtitle = findProductSubtitle(scope, heading.text, chosen?.display ?? '');
      return {
        kind: 'product',
        title: clampText(heading.text, 300),
        ...(siteLine(doc) ? { source_line: siteLine(doc) } : {}),
        ...(subtitle ? { subtitle } : {}),
        price: chosen?.display ?? null,
        ...(chosen?.display && chosen.currency ? { currency: chosen.currency } : {}),
        price_conditions: conditions.conditions,
        images,
        selected_variant: selected.fields,
        attributes: attributes.fields,
      };
    }

    const title = cleanText(
      chosenFacts?.name || heading.text || ogTitle || fallbackTitle,
    );
    if (!title) return null;
    if (!identityClear && isOgProduct && (ogTitle || heading.text)) {
      identityClear = true;
    }
    const scope = heading.el
      ? findProductScope(doc, heading.el)
      : doc.querySelector('main') ?? doc.querySelector('article') ?? doc.body;
    const offers = chosenFacts?.offers ?? [];
    const amounts = offers
      .map((offer) => offer.amount)
      .filter((amount): amount is number => amount !== null);
    const uniqueAmounts = Array.from(new Set(amounts.map((amount) => amount.toFixed(4))));
    const targetAmounts = [...new Set([...amounts, ...offers.map((offer) => numericPriceValue(offer.rawPrice)).filter((n): n is number => n !== null)])];
    if (ogPriceAmount) {
      const ogNumber = numericPriceValue(ogPriceAmount);
      if (ogNumber !== null) targetAmounts.push(ogNumber);
    }
    // 只从当前商品范围找价格；不用全页兜底，避免把推荐/对比商品的价格误当成主商品价格。
    const candidates = collectPriceCandidates(scope, targetAmounts);
    const matchingCandidate = candidates.find((candidate) => candidate.matchesTarget);
    let priceDisplay = matchingCandidate?.display ?? '';
    if (!priceDisplay) {
      const uniqueOffer =
        uniqueAmounts.length === 1
          ? offers.find((offer) => offer.amount !== null)
          : offers.length === 1
            ? offers[0]
            : undefined;
      let structuredFallback = '';
      if (uniqueOffer) {
        structuredFallback = displayFromAmount(uniqueOffer.rawPrice, uniqueOffer.currency);
      } else if (ogPriceAmount) {
        structuredFallback = displayFromAmount(ogPriceAmount, ogCurrency);
      }
      // 有明确结构化目标价时，页面里没对上目标价的 .price 节点可能是推荐商品/对比表；
      // 宁可用结构化价格+币种格式化，也不能误取无关商品的价格。没有结构化目标价时才取可见候选。
      priceDisplay = structuredFallback || candidates[0]?.display || '';
    }
    const currency = priceDisplay
      ? inferCurrency(
          priceDisplay,
          chosenFacts?.offers.find((offer) => offer.currency)?.currency || ogCurrency,
        )
      : '';
    const images: TemplateImage[] = [];
    const seen = new Set<string>();
    let imageOverflow = false;
    for (const raw of chosenFacts?.images ?? []) {
      if (pushTemplateImageUrl(images, seen, raw, pageUrl) === 'overflow') {
        imageOverflow = true;
        break;
      }
    }
    if (!imageOverflow) {
      imageOverflow = collectDomProductImages(scope, pageUrl, images, seen);
    }
    if (!imageOverflow) {
      const outerScope = findOuterProductScope(doc, heading.el);
      imageOverflow = collectOuterProductImages(outerScope, scope, pageUrl, images, seen);
    }
    if (!imageOverflow && images.length === 0) {
      if (pushTemplateImageUrl(images, seen, getMeta(doc, 'og:image'), pageUrl) === 'overflow') {
        imageOverflow = true;
      }
      if (!imageOverflow) {
        for (const raw of queryAllSafe(doc, 'meta')) {
          const prop = (raw.getAttribute('property') || raw.getAttribute('name') || '').toLowerCase();
          if (prop === 'og:image' || prop === 'twitter:image') {
            if (pushTemplateImageUrl(images, seen, raw.getAttribute('content') ?? '', pageUrl) === 'overflow') {
              imageOverflow = true;
              break;
            }
          }
        }
      }
    }
    if (imageOverflow) return null;
    const selected = collectSelectedVariants(scope, doc);
    const attributes = collectProductAttributesDetailed(scope, chosenFacts?.additionalProperties ?? []);
    const conditions = collectPriceConditions(scope);
    if (selected.overflow || attributes.overflow || conditions.overflow) return null;
    const subtitle = findProductSubtitle(scope, title, priceDisplay);
    const brand = chosenFacts?.brand ?? '';
    const sourceLine = [siteLine(doc), brand].filter((part, index, arr) => part && arr.indexOf(part) === index).join(' · ');
    const validFields =
      images.length > 0 ||
      selected.fields.length > 0 ||
      attributes.fields.length > 0 ||
      conditions.conditions.length > 0;
    // 价格缺失但商品身份明确且已有图片/款式/属性/条件等有效字段时保留模板；价格标记为 null，
    // 不推断、不拿其他商品价格顶替。只有标题、没有任何有效字段时仍回退普通正文。
    if (!priceDisplay && !(identityClear && validFields)) return null;
    return {
      kind: 'product',
      title: clampText(title, 300),
      ...(sourceLine ? { source_line: sourceLine } : {}),
      ...(subtitle ? { subtitle } : {}),
      price: priceDisplay || null,
      ...(currency ? { currency } : {}),
      price_conditions: conditions.conditions,
      images,
      selected_variant: selected.fields,
      attributes: attributes.fields,
    };
  } catch {
    return null;
  }
}
