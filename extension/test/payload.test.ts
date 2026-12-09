import { describe, expect, it } from 'vitest';
import {
  buildArticlePayload,
  buildImagesPayload,
  checkPayloadLimits,
  MAX_ARTICLE_IMAGES,
  MAX_PAGE_IMAGES,
  readMinutes,
  sourceFromPage,
} from '../src/lib/payload';
import type { CollectedPageImage } from '../src/lib/collect';

describe('capture 载荷构建', () => {
  it('sourceFromPage 提取站点域名并保留空元数据', () => {
    const source = sourceFromPage('https://example.com/post?a=1', '页面标题');
    expect(source).toEqual({
      url: 'https://example.com/post?a=1',
      title: '页面标题',
      site: 'example.com',
      author: null,
      published_at: null,
      excerpt: null,
    });
  });

  it('buildImagesPayload 映射字段并限制图片数量', () => {
    const images: CollectedPageImage[] = Array.from({ length: 250 }, (_, i) => ({
      url: `https://example.com/${i}.jpg`,
      alt: '',
      caption: '',
      width: 10,
      height: 20,
    }));
    const payload = buildImagesPayload(sourceFromPage('https://example.com', 't'), images);
    expect(payload.kind).toBe('images');
    expect(MAX_PAGE_IMAGES).toBe(50);
    expect(payload.images).toHaveLength(MAX_PAGE_IMAGES);
    expect(payload.images[0]).toEqual({
      url: 'https://example.com/0.jpg',
      alt: '',
      caption: '',
      width: 10,
      height: 20,
      role: 'cover',
    });
  });

  it('readMinutes 至少 1 分钟', () => {
    expect(readMinutes('')).toBe(1);
    expect(readMinutes('word '.repeat(440))).toBe(2);
    expect(readMinutes('中'.repeat(800))).toBe(2);
  });

  it('buildArticlePayload 把封面放首位并对内联图去重', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: 'https://example.com/cover.jpg',
      inlineImages: [
        'https://example.com/inline.jpg',
        'https://example.com/cover.jpg',
        'https://example.com/inline.jpg#frag',
      ],
    });
    expect(payload.kind).toBe('article');
    expect(payload.images).toEqual([
      { url: 'https://example.com/cover.jpg', role: 'cover' },
      { url: 'https://example.com/inline.jpg', role: 'inline' },
    ]);
    expect(payload.article.reading_min).toBe(1);
  });

  it('正文配图优先占满 200 张，超出部分截断', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: 'https://example.com/cover.jpg',
      inlineImages: Array.from({ length: 250 }, (_, i) => `https://example.com/i-${i}.jpg`),
    });
    expect(payload.images).toHaveLength(MAX_ARTICLE_IMAGES);
    expect(payload.images[0]).toEqual({ url: 'https://example.com/cover.jpg', role: 'cover' });
    expect(payload.images[1]).toEqual({ url: 'https://example.com/i-0.jpg', role: 'inline' });
    expect(payload.images.at(-1)?.url).toBe('https://example.com/i-198.jpg');
  });

  it('页面批量存图仍严格限制 50 张，文章图片单独放宽到 200 张', () => {
    const pageImages = Array.from({ length: 51 }, (_, i) => ({
      url: `https://example.com/p-${i}.jpg`,
      alt: '',
      caption: '',
      width: 1,
      height: 1,
    }));
    const page = buildImagesPayload(sourceFromPage('https://example.com', 't'), pageImages);
    expect(page.images).toHaveLength(MAX_PAGE_IMAGES);
    const article = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: '# 标题',
      html: '<h1>标题</h1>',
      text: '标题',
      cover: null,
      inlineImages: Array.from({ length: 201 }, (_, i) => `https://example.com/a-${i}.jpg`),
    });
    expect(article.images).toHaveLength(MAX_ARTICLE_IMAGES);
  });

  it('checkPayloadLimits 按载荷类型分别拦 51 张页面图与 201 张文章图', () => {
    const source = sourceFromPage('https://example.com', 't');
    const page = buildImagesPayload(source, []);
    page.images = Array.from({ length: 51 }, (_, i) => ({ url: `https://example.com/p-${i}.jpg`, alt: '', caption: '', width: 1, height: 1, role: 'cover' }));
    expect(checkPayloadLimits(page)).toContain('50');
    const article = buildArticlePayload(source, {
      markdown: '# x', html: '<p>x</p>', text: 'x', cover: null, inlineImages: [],
    });
    article.images = Array.from({ length: 201 }, (_, i) => ({ url: `https://example.com/a-${i}.jpg`, role: 'inline' }));
    expect(checkPayloadLimits(article)).toContain('200');
  });

  it('checkPayloadLimits 拦住超过 1MB 的 markdown', () => {
    const payload = buildArticlePayload(sourceFromPage('https://example.com/a', '文章'), {
      markdown: 'a'.repeat(1024 * 1024 + 1),
      html: '<p>a</p>',
      text: 'a',
      cover: null,
      inlineImages: [],
    });
    expect(checkPayloadLimits(payload)).toContain('1MB');
  });

  it('checkPayloadLimits 对正常内容返回 null', () => {
    const payload = buildImagesPayload(sourceFromPage('https://example.com', 't'), [
      { url: 'https://example.com/a.jpg', alt: '', caption: '', width: 1, height: 1 },
    ]);
    expect(checkPayloadLimits(payload)).toBeNull();
  });
});
