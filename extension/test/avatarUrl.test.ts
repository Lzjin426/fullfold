import { describe, expect, it } from 'vitest';
import {
  authorAvatarFetchCandidates,
  upgradeAuthorAvatarUrl,
  upgradeXAuthorAvatarUrl,
} from '../src/lib/avatarUrl';
import { upgradeXiaohongshuImageUrl } from '../src/lib/imageResolve';
import {
  BILI_OPUS_AVATAR,
  BILI_VIDEO_AVATAR,
  CSDN_AUTHOR_AVATAR,
  SSPAI_AUTHOR_AVATAR,
  UNSPLASH_AVATAR,
  WEIBO_AVATAR,
} from './capture-quality/multisite-fixtures';
import { PINTEREST_CLOSEUP_AVATAR } from './capture-quality/multisite2-fixtures';

const SUBSTACK_AVATAR =
  'https://substackcdn.com/image/fetch/w_36,h_36,c_fill,f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fexample-avatar.png';

describe('X 作者头像 URL 升级', () => {
  it.each(['normal', 'bigger', 'mini', 'x96', '200x200', '400x400'])(
    '_%s 统一升级为 _400x400 并保留扩展名/query/hash',
    (suffix) => {
      const input = `https://pbs.twimg.com/profile_images/1/alice_${suffix}.jpg?format=jpg&name=small#avatar`;
      expect(upgradeXAuthorAvatarUrl(input)).toBe(
        'https://pbs.twimg.com/profile_images/1/alice_400x400.jpg?format=jpg&name=small#avatar',
      );
    },
  );

  it('无尺寸后缀原图保持不变；协议相对/大小写主机仍识别', () => {
    expect(upgradeXAuthorAvatarUrl('https://pbs.twimg.com/profile_images/1/alice.jpg')).toBe(
      'https://pbs.twimg.com/profile_images/1/alice.jpg',
    );
    expect(upgradeXAuthorAvatarUrl('//pbs.twimg.com/profile_images/1/alice_normal.png')).toBe(
      'https://pbs.twimg.com/profile_images/1/alice_400x400.png',
    );
  });

  it('不误伤 /media/、/card_img/ 与其它主机', () => {
    const media = 'https://pbs.twimg.com/media/Abc_normal.jpg?format=jpg&name=small';
    const card = 'https://pbs.twimg.com/card_img/1/cover_normal.jpg?format=jpg&name=small';
    expect(upgradeXAuthorAvatarUrl(media)).toBe(media);
    expect(upgradeXAuthorAvatarUrl(card)).toBe(card);
    const other = 'https://cdn.example.com/profile_images/1/alice_normal.jpg';
    expect(upgradeXAuthorAvatarUrl(other)).toBe(other);
  });
});

describe('其他站点头像 URL 白名单规则（含夹具）', () => {
  it('Substack：只放大 image/fetch 变换段的小 w_/h_，保留编码源地址与其它参数', () => {
    expect(upgradeAuthorAvatarUrl(SUBSTACK_AVATAR)).toBe(
      'https://substackcdn.com/image/fetch/w_256,h_256,c_fill,f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fexample-avatar.png',
    );
    const large = SUBSTACK_AVATAR.replace('w_36,h_36', 'w_512,h_512');
    expect(upgradeAuthorAvatarUrl(large)).toBe(large);
    const custom = 'https://blog.example.com/images/alice.png';
    expect(upgradeAuthorAvatarUrl(custom)).toBe(custom);
  });

  it('Unsplash：profile 头像 ?w=64 → ?w=256，保留 ixid 等参数且不动签名 s=', () => {
    expect(UNSPLASH_AVATAR).toBe('https://images.unsplash.com/profile-example-alice?w=64');
    expect(upgradeAuthorAvatarUrl(UNSPLASH_AVATAR)).toBe(
      'https://images.unsplash.com/profile-example-alice?w=256',
    );
    expect(
      upgradeAuthorAvatarUrl('https://images.unsplash.com/profile-1?ixid=abc&w=64&h=64&q=80'),
    ).toBe('https://images.unsplash.com/profile-1?ixid=abc&w=256&h=256&q=80');
    const signed = 'https://images.unsplash.com/profile-1?w=64&s=secret';
    expect(upgradeAuthorAvatarUrl(signed)).toBe(signed);
    // 正文作品图不走头像规则（由 imageFetch 原图规则处理）。
    const work = 'https://images.unsplash.com/photo-123?w=400';
    expect(upgradeAuthorAvatarUrl(work)).toBe(work);
  });

  it('掘金：passport byteacctimg 的 ~50x50 → ~300x300，保留扩展名与签名 query', () => {
    const input =
      'https://p9-passport.byteacctimg.com/img/user-avatar/alice~50x50.awebp?x-expires=1&x-signature=abc';
    expect(upgradeAuthorAvatarUrl(input)).toBe(
      'https://p9-passport.byteacctimg.com/img/user-avatar/alice~300x300.awebp?x-expires=1&x-signature=abc',
    );
    const avatar160 = 'https://p26-passport.byteacctimg.com/img/user-avatar/bob~160x160.awebp';
    expect(upgradeAuthorAvatarUrl(avatar160)).toBe(
      'https://p26-passport.byteacctimg.com/img/user-avatar/bob~300x300.awebp',
    );
    // 签名正文图不属于头像规则
    const signedBody =
      'https://p9-xtjj-sign.byteimg.com/tos-cn-i-example/example-image~tplv-example.awebp?x-signature=x';
    expect(upgradeAuthorAvatarUrl(signedBody)).toBe(signedBody);
  });

  it('Pinterest：75x75_RS 头像目录升级到 originals，非小尺寸目录保持', () => {
    expect(PINTEREST_CLOSEUP_AVATAR).toBe('https://i.pinimg.com/75x75_RS/11/22/33/example-avatar.jpg');
    expect(upgradeAuthorAvatarUrl(PINTEREST_CLOSEUP_AVATAR)).toBe(
      'https://i.pinimg.com/originals/11/22/33/example-avatar.jpg',
    );
    const already = 'https://i.pinimg.com/736x/11/22/33/example.jpg';
    expect(upgradeAuthorAvatarUrl(already)).toBe(already);
  });

  it('少数派：只去掉确认的 imageMogr2 小缩略段，保留签名等其它参数', () => {
    expect(SSPAI_AUTHOR_AVATAR).toBe(
      'https://cdnfile.sspai.com/example/2026/12/01/avatar-alice.jpeg?imageMogr2/thumbnail/!100x100r',
    );
    expect(upgradeAuthorAvatarUrl(SSPAI_AUTHOR_AVATAR)).toBe(
      'https://cdnfile.sspai.com/example/2026/12/01/avatar-alice.jpeg',
    );
    expect(
      upgradeAuthorAvatarUrl(
        'https://cdnfile.sspai.com/example/avatar.jpeg?imageMogr2/thumbnail/!100x100r&sign=keep&t=1',
      ),
    ).toBe('https://cdnfile.sspai.com/example/avatar.jpeg?sign=keep&t=1');
    expect(
      upgradeAuthorAvatarUrl(
        'https://cdnfile.sspai.com/example/avatar.jpeg?imageMogr2/thumbnail/!100x100r/format/webp',
      ),
    ).toBe('https://cdnfile.sspai.com/example/avatar.jpeg?imageMogr2/format/webp');
  });

  it('B 站：@96w 等压缩后缀剥离回原图（与 cleanBiliImage 一致）', () => {
    expect(BILI_VIDEO_AVATAR).toBe('https://i0.hdslb.com/bfs/face/example-alice.jpg');
    expect(BILI_OPUS_AVATAR).toBe('https://i1.hdslb.com/bfs/face/example-opus-alice.jpg');
    expect(upgradeAuthorAvatarUrl(`${BILI_OPUS_AVATAR}@96w`)).toBe(BILI_OPUS_AVATAR);
    expect(upgradeAuthorAvatarUrl('//i0.hdslb.com/bfs/face/member/noface.jpg@96w_96h_1c')).toBe(
      'https://i0.hdslb.com/bfs/face/member/noface.jpg',
    );
  });

  it('CSDN：!1 已经是 200×200 保持不变，!2/!3/!4 小尺寸升级到 !1', () => {
    expect(CSDN_AUTHOR_AVATAR).toBe('https://profile-avatar.csdnimg.cn/example-alice.jpg!1');
    expect(upgradeAuthorAvatarUrl(CSDN_AUTHOR_AVATAR)).toBe(CSDN_AUTHOR_AVATAR);
    expect(upgradeAuthorAvatarUrl('https://profile-avatar.csdnimg.cn/alice.jpg!2')).toBe(
      'https://profile-avatar.csdnimg.cn/alice.jpg!1',
    );
    expect(upgradeAuthorAvatarUrl('https://i-avatar.csdnimg.cn/alice.jpg!4')).toBe(
      'https://i-avatar.csdnimg.cn/alice.jpg!1',
    );
  });

  it('微博/微信/即刻/未确认站点保持原 URL，只享受 192 输出', () => {
    expect(upgradeAuthorAvatarUrl(WEIBO_AVATAR)).toBe(WEIBO_AVATAR);
    const wechat = 'https://wx.qlogo.cn/mmhead/example/0';
    expect(upgradeAuthorAvatarUrl(wechat)).toBe(wechat);
    const jike = 'https://cdnv2.ruguoapp.com/example-avatar.jpg?imageMogr2/auto-orient';
    expect(upgradeAuthorAvatarUrl(jike)).toBe(jike);
    const ordinary = 'https://cdn.example.com/u/alice-36.png';
    expect(upgradeAuthorAvatarUrl(ordinary)).toBe(ordinary);
  });

  it('小红书：保留 WB_DFT/签名参数，只清 imageView2/watermark/wm 与 imageMogr2 缩放处理段', () => {
    expect(
      upgradeXiaohongshuImageUrl(
        'https://sns-avatar-qc.xhscdn.com/avatar/a.jpg?imageView2=1&x-signature=keep',
      ),
    ).toBe('https://sns-avatar-qc.xhscdn.com/avatar/a.jpg?x-signature=keep');
    expect(
      upgradeXiaohongshuImageUrl(
        'https://sns-avatar-qc.xhscdn.com/avatar/a.jpg?imageMogr2/thumbnail/!100x100r&sign=keep',
      ),
    ).toBe('https://sns-avatar-qc.xhscdn.com/avatar/a.jpg?sign=keep');
    const autoOrient =
      'https://sns-avatar-qc.xhscdn.com/avatar/a.jpg?imageMogr2/auto-orient&sign=keep';
    expect(upgradeXiaohongshuImageUrl(autoOrient)).toBe(autoOrient);
  });

  it('每个白名单规则的抓取候选都是「升级地址 → 原始地址」，失败回退不丢头像', () => {
    const cases: Array<[string, string]> = [
      [
        'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
        'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      ],
      [
        SUBSTACK_AVATAR,
        'https://substackcdn.com/image/fetch/w_256,h_256,c_fill,f_auto,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fexample-avatar.png',
      ],
      [UNSPLASH_AVATAR, 'https://images.unsplash.com/profile-example-alice?w=256'],
      [
        'https://p9-passport.byteacctimg.com/img/user-avatar/alice~50x50.awebp',
        'https://p9-passport.byteacctimg.com/img/user-avatar/alice~300x300.awebp',
      ],
      [PINTEREST_CLOSEUP_AVATAR, 'https://i.pinimg.com/originals/11/22/33/example-avatar.jpg'],
      [SSPAI_AUTHOR_AVATAR, 'https://cdnfile.sspai.com/example/2026/12/01/avatar-alice.jpeg'],
      [
        `${BILI_OPUS_AVATAR}@96w`,
        BILI_OPUS_AVATAR,
      ],
      [
        'https://profile-avatar.csdnimg.cn/alice.jpg!2',
        'https://profile-avatar.csdnimg.cn/alice.jpg!1',
      ],
    ];
    for (const [raw, upgraded] of cases) {
      expect(authorAvatarFetchCandidates(raw)).toEqual([upgraded, raw]);
    }
  });

  it('抓取候选：升级地址优先，原地址兜底；不重复同一地址', () => {
    expect(authorAvatarFetchCandidates(UNSPLASH_AVATAR)).toEqual([
      'https://images.unsplash.com/profile-example-alice?w=256',
      'https://images.unsplash.com/profile-example-alice?w=64',
    ]);
    expect(authorAvatarFetchCandidates('https://cdn.example.com/a.png')).toEqual([
      'https://cdn.example.com/a.png',
    ]);
    expect(authorAvatarFetchCandidates('https://pbs.twimg.com/profile_images/1/a_400x400.jpg')).toEqual([
      'https://pbs.twimg.com/profile_images/1/a_400x400.jpg',
      'https://pbs.twimg.com/profile_images/1/a_normal.jpg',
      'https://pbs.twimg.com/profile_images/1/a_bigger.jpg',
      'https://pbs.twimg.com/profile_images/1/a_mini.jpg',
      'https://pbs.twimg.com/profile_images/1/a_x96.jpg',
      'https://pbs.twimg.com/profile_images/1/a_200x200.jpg',
    ]);
    expect(authorAvatarFetchCandidates('')).toEqual([]);
  });
});
