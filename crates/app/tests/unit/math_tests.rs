use super::{
        FONTS, FONT_PX, claim_block, inline_tex, is_block, on_pixels, parse, render_html, snap,
        standalone_dollar_block, standalone_environment, valid,
    };

    #[test]
    fn block_detection() {
        assert!(is_block("\\begin{align}a&=b\\end{align}"));
        assert!(is_block("\\begin\n{CD}A @>>> B\\end{CD}"));
        assert!(is_block("x\\tag{1}"));
        assert!(!is_block("\\begin{align*}a\\end{align*}"));
        assert!(!is_block("\\frac{a}{b}"));
    }

    #[test]
    fn multiline_equations_are_display_math() {
        assert!(is_block("V &= I R \\\nQ_c &= 2I"));
    }

    /// 行内公式只接管真正像数学的 `$…$`：价格、空串、首尾空白、数字区间一律留在正文。
    #[test]
    fn inline_math_claims_only_math() {
        for source in [
            "$E = mc^2$",
            "$\\alpha + \\beta$",
            "$x$",
            "$\\frac{a}{b}$",
            "$1/2$",
            "$\\sum_{i=1}^{n} i^2$",
        ] {
            assert!(inline_tex(source, None).is_some(), "{source}");
        }
        for source in [
            "$5 and $",   // 价格区间的前半截，结尾空白
            "$5$",        // 纯数字
            "$100$",      // 纯数字
            "$5-$",       // 价格后的连字符
            "$ x $",      // 首尾空白，更像正文
            "$ $",        // 空公式
            "$$",         // 空
            "$\\frac{a$", // KaTeX 语法错误
            "$\\notacommand{x}$",
        ] {
            assert!(inline_tex(source, None).is_none(), "{source}");
        }
        // 闭合 `$` 后紧跟数字：价格，不接管（Pandoc 规则）
        assert!(inline_tex("$5 and $", Some(b'1')).is_none());
    }

    /// 独占一段的 `\begin{...}` 环境按块级公式处理，散落在正文里的不算；
    /// 环境名必须在 KaTeX 数学环境白名单里。
    #[test]
    fn block_environments_are_recognized() {
        assert!(standalone_environment(
            "\\begin{align}\na &= b \\\\\nc &= d\n\\end{align}"
        )
        .is_some());
        assert!(standalone_environment("\\begin{equation}E = mc^2\\end{equation}").is_some());
        assert!(standalone_environment("\\begin{bmatrix}a & b\\\\ c & d\\end{bmatrix}").is_some());
        assert!(standalone_environment("\\begin{align*}a\\end{align*}").is_some());
        assert!(standalone_environment("\\begin{document}x\\end{document}").is_none());
        assert!(standalone_environment("\\begin{align}a\\end{align*}").is_none());
        assert!(standalone_environment("前文 \\begin{align}a\\end{align}").is_none());
        assert!(standalone_environment("\\begin{align}未闭合").is_none());
        // 单行 `$$…$$` 的段落形态
        assert_eq!(standalone_dollar_block("$$E = mc^2$$"), Some("E = mc^2"));
        assert_eq!(standalone_dollar_block("  $$ \\frac{a}{b} $$  "), Some("\\frac{a}{b}"));
        assert_eq!(standalone_dollar_block("$$$$"), None);
        assert_eq!(standalone_dollar_block("$$a$$ b $$"), None);
    }

    fn mdast(source: &str) -> markdown::mdast::Node {
        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        markdown::to_mdast(source, &options).expect("解析 Markdown")
    }

    fn inline_sources(ast: &markdown::mdast::Node, source: &str) -> Vec<(String, Option<u8>)> {
        let mut out = Vec::new();
        collect_math(ast, source, &mut out, &mut 0, &mut Vec::new(), &mut Vec::new(), &mut Vec::new());
        out
    }

    /// 单行 `$$…$$`（mdast 给的是 Paragraph([InlineMath])）与带首行 meta 的
    /// `Node::Math` 都要按块级公式接管。
    #[test]
    fn block_claims_single_line_dollar_and_meta() {
        for (src, tex) in [
            ("$$E = mc^2$$", "E = mc^2"),
            ("$$ \\frac{a}{b} $$", "\\frac{a}{b}"),
            ("$$\\int_0^1 x^2\\,dx$$", "\\int_0^1 x^2\\,dx"),
        ] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            let claimed = claim_block(node, src).unwrap_or_else(|| panic!("{src} 未接管"));
            assert!(claimed.display, "{src}");
            assert_eq!(claimed.tex, tex, "{src}");
            assert!(render_html(&claimed.tex, true).is_some(), "{src}");
        }
        // `$$ a=b\nc=d\n$$`：首行在 meta，其余在 value，要拼回同一公式。
        let src = "$$ a=b\nc=d\n$$";
        let ast = mdast(src);
        let node = ast.children().and_then(|c| c.first()).unwrap();
        let claimed = claim_block(node, src).expect("meta 块级公式");
        assert_eq!(claimed.tex, "a=b\\\\\nc=d");
        assert!(render_html(&claimed.tex, true).is_some());
    }

    /// 公式里的行尾空格（Break）、`a*b*c`（Emphasis）、`<x,y>`（Html）、
    /// `[a,b](x)`（Link）都不该让 `\begin{…}` 段落被误拒。
    #[test]
    fn block_claims_environments_with_inline_markup() {
        for src in [
            "\\begin{align}a &= b \\\\   \nc &= d\\end{align}",
            "\\begin{align} a*b+c*d \\end{align}",
            "\\begin{align} <x, y> \\end{align}",
            "\\begin{align} [a,b](x) \\end{align}",
            "\\begin{align*} a &= b \\end{align*}",
            "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
        ] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            let claimed = claim_block(node, src).unwrap_or_else(|| panic!("{src} 未接管"));
            assert_eq!(claimed.tex, src.trim(), "{src}");
            assert!(render_html(&claimed.tex, true).is_some(), "{src}");
        }
        for src in ["\\begin{align}a &= b", "前文 \\begin{align}a\\end{align}"] {
            let ast = mdast(src);
            let node = ast.children().and_then(|c| c.first()).expect(src);
            assert!(claim_block(node, src).is_none(), "{src}");
        }
    }

    /// 中文紧邻价格不能当公式：不含反斜杠却含 CJK、或数字开头紧跟中文，直接拒绝；
    /// 同时真正的行内公式（含 `\text{中文}`）仍然接管。
    #[test]
    fn inline_rejects_cjk_prices_and_keeps_following_math() {
        for src in ["花了$5买了$x$个", "门票$5，公式$E=mc^2$"] {
            let ast = mdast(src);
            let inline = inline_sources(&ast, src);
            assert!(!inline.is_empty(), "{src} 应有候选");
            for (source, after) in &inline {
                assert!(inline_tex(source, *after).is_none(), "{src}: {source}");
            }
        }
        // 行内公式在价格之前时不受影响；价格本身仍保持原文。
        let src = "先看公式$x$，门票$5";
        let ast = mdast(src);
        let inline = inline_sources(&ast, src);
        let claimed: Vec<&str> = inline
            .iter()
            .filter(|(source, after)| inline_tex(source, *after).is_some())
            .map(|(source, _)| source.as_str())
            .collect();
        assert_eq!(claimed, vec!["$x$"], "{inline:?}");
        // 注：`$5，公式$E=mc^2$` 只有 3 个 `$`，markdown-rs 会把第一对配成一个节点，
        // 后续公式的 `$` 已被配掉，插件只能保证不再把价格渲染成公式、原文完整保留。
        let src = "门票$5，公式$E=mc^2$";
        let ast = mdast(src);
        let inline = inline_sources(&ast, src);
        assert_eq!(inline.len(), 1);
        assert_eq!(inline[0].0, "$5，公式$");
        assert_eq!(inline[0].1, Some(b'E'));
        assert!(inline.iter().all(|(source, after)| inline_tex(source, *after).is_none()));
        // 命令 + 中文（\text）是合法公式。
        assert!(inline_tex("$\\text{中文} + x$", None).is_some());
        assert!(inline_tex("$5买了$", None).is_none());
        assert!(inline_tex("$5，公式$", None).is_none());
    }

    /// 验收口径里的公式类型都能被 KaTeX 接受：分数、积分、矩阵、对齐。
    #[test]
    fn display_maths_render() {
        for src in [
            "\\frac{a}{b}",
            "\\int_0^1 x^2 \\, dx",
            "\\begin{bmatrix} a & b \\\\ c & d \\end{bmatrix}",
            "\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}",
            "\\begin{align} a &= b \\\\ c &= d \\end{align}",
        ] {
            assert!(render_html(src, true).is_some(), "{src}");
        }
    }

    /// 用 TextView 同款解析器（GFM + math_text/math_flow）切分验收文章：
    /// 行内公式被接管，价格与代码里的 `$` 保持原文，块级公式落在 Math 节点上。
    #[test]
    fn article_math_split_is_correct() {
        const SAMPLE: &str = r#"行内 $E = mc^2$ 与 $\alpha + \beta$ 以及 $x = \frac{-b}{2a}$。

价格 $5 和 $10，区间 $5-$10 元，行内代码 `$PATH`。

```bash
echo "$HOME costs $5"
```

$$
\frac{a}{b} + \int_0^1 x^2\,dx
$$

\begin{align}
a &= b \\
c &= d
\end{align}
"#;

        let mut options = markdown::ParseOptions::gfm();
        options.constructs.math_text = true;
        options.constructs.math_flow = true;
        let ast = markdown::to_mdast(SAMPLE, &options).expect("解析验收文章");

        let mut inline = Vec::new();
        let mut blocks = 0;
        let mut code_blocks = Vec::new();
        let mut inline_codes = Vec::new();
        let mut environments = Vec::new();
        collect_math(&ast, SAMPLE, &mut inline, &mut blocks, &mut code_blocks, &mut inline_codes, &mut environments);

        let claimed: Vec<&str> = inline
            .iter()
            .filter(|(source, after)| inline_tex(source, *after).is_some())
            .map(|(source, _)| source.as_str())
            .collect();
        assert_eq!(
            claimed,
            vec!["$E = mc^2$", "$\\alpha + \\beta$", "$x = \\frac{-b}{2a}$"],
            "只有真正的数学被接管"
        );
        // 价格：第一对 `$` 后面紧跟数字，第二对也落在价格区间里。
        assert!(inline.iter().any(|(source, after)| source == "$5 和 $" && *after == Some(b'1')));
        for (source, _) in &inline {
            if source.contains("5") && !source.contains('\\') {
                assert!(inline_tex(source, Some(b'1')).is_none(), "{source}");
            }
        }
        // `$PATH` 是行内代码，不在公式候选里。
        assert!(inline_codes.iter().any(|code| code == "$PATH"));
        assert!(!inline.iter().any(|(source, _)| source == "$PATH$"));
        // 围栏代码块与块级公式都还在原来的位置。
        assert!(code_blocks.iter().any(|code| code.contains("echo \"$HOME costs $5\"")));
        assert_eq!(blocks, 1, "$$ 块级公式");
        assert_eq!(environments.len(), 1, "\\begin{{align}} 独占段落");
        assert!(standalone_environment(&environments[0]).is_some());
    }

    fn collect_math(
        node: &markdown::mdast::Node,
        source: &str,
        inline: &mut Vec<(String, Option<u8>)>,
        blocks: &mut usize,
        code_blocks: &mut Vec<String>,
        inline_codes: &mut Vec<String>,
        environments: &mut Vec<String>,
    ) {
        match node {
            markdown::mdast::Node::InlineMath(_) => {
                if let Some(position) = node.position() {
                    inline.push((
                        source[position.start.offset..position.end.offset].to_string(),
                        source.as_bytes().get(position.end.offset).copied(),
                    ));
                }
            }
            markdown::mdast::Node::Math(math) => {
                assert!(!math.value.trim().is_empty());
                *blocks += 1;
            }
            markdown::mdast::Node::Code(code) => code_blocks.push(code.value.clone()),
            markdown::mdast::Node::InlineCode(code) => inline_codes.push(code.value.clone()),
            markdown::mdast::Node::Paragraph(paragraph) => {
                if let Some(position) = node.position() {
                    let text = source[position.start.offset..position.end.offset].to_string();
                    if standalone_environment(&text).is_some() {
                        environments.push(text);
                    }
                }
                let _ = paragraph;
            }
            _ => {}
        }
        if let Some(children) = node.children() {
            for child in children {
                collect_math(child, source, inline, blocks, code_blocks, inline_codes, environments);
            }
        }
    }

    /// DirectWrite and fontdb pick faces by these bits, not the face name:
    /// upstream marks every face Regular, so Windows drew `(` from Main-Italic (#214).
    #[test]
    fn katex_faces_carry_their_style_bits() {
        let be = |d: &[u8], o: usize| u16::from_be_bytes([d[o], d[o + 1]]) as usize;
        let table = |d: &[u8], tag: &[u8]| {
            (0..be(d, 4))
                .map(|i| 12 + 16 * i)
                .find(|&o| &d[o..o + 4] == tag)
                .map(|o| u32::from_be_bytes(d[o + 8..o + 12].try_into().unwrap()) as usize)
                .unwrap()
        };
        let mut n = 0;
        for (p, d) in FONTS.iter() {
            let sub = p.rsplit('-').next().unwrap();
            let (it, bd) = (sub.contains("Italic"), sub.contains("Bold"));
            let (fs, ms) = (be(d, table(d, b"OS/2") + 62), be(d, table(d, b"head") + 44));
            assert_eq!(
                (fs & 1 != 0, fs & 0x20 != 0, fs & 0x40 != 0),
                (it, bd, !it && !bd),
                "{p} fsSelection"
            );
            assert_eq!((ms & 2 != 0, ms & 1 != 0), (it, bd), "{p} macStyle");
            n += 1;
        }
        assert_eq!(n, 20);
    }

    #[test]
    fn katex_html_parses() {
        let html = render_html("\\frac{a}{b}+\\sqrt{x}", false).unwrap();
        let root = parse(&html).unwrap();
        assert!(root.find("katex-html").is_some());
        assert!(root.find("frac-line").is_some());
        assert!(render_html("\\frac{a", false).is_none());
        assert!(!valid("\\frac{a"));
        assert!(valid("\\frac{a}{b}"));
    }

    /// A fraction's bar (0.04em, half a pixel once snapped) is drawn whole device pixels thick
    /// wherever the equation sits: the numerator's height (`N`, `N^2`, `\sqrt{N}`, a fraction in it)
    /// moves it by any part of a pixel, and none of those may lose it.
    #[test]
    fn a_fraction_bar_is_always_on_a_pixel() {
        for src in [
            "\\frac{n}{2}",
            "\\frac{N}{2}",
            "\\frac{N^2}{2}",
            "\\frac{\\sqrt{N}}{2}",
            "\\frac{\\frac{N}{2}}{3}",
            "\\frac{A_1}{B}",
        ] {
            let root = parse(&render_html(src, false).unwrap()).unwrap();
            let bar = root.find("frac-line").unwrap_or_else(|| panic!("{src}: no bar"));
            assert_eq!(bar.style("border-bottom-width"), Some("0.04em"), "{src}");
        }
        let h = snap(0.04 * FONT_PX);
        assert_eq!(h, 0.5);
        for scale in [1., 1.5, 2., 3.] {
            for i in 0..400 {
                let y = 30. + i as f32 / 97.;
                let (a, b) = on_pixels(y, h, scale);
                let (da, db) = (a * scale, b * scale);
                assert!(
                    (da - da.round()).abs() < 1e-3 && (db - db.round()).abs() < 1e-3,
                    "{y} at {scale}x: {da}..{db}"
                );
                assert!(db - da >= 0.999, "{y} at {scale}x: {da}..{db}");
                // never more than half a device pixel from where it was laid out
                assert!((da - y * scale).abs() <= 0.5 + 1e-3, "{y} at {scale}x");
            }
        }
        // a wider rect keeps its length to within a device pixel
        let (a, b) = on_pixels(10.3, 7.4, 2.);
        assert!(((b - a) - 7.4).abs() <= 0.5);
    }
