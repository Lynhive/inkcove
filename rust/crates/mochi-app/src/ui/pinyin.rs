//! 编辑器斜杠菜单与命令过滤的轻量级汉字拼音（全拼 + 首字母）匹配器。

/// 判断 `text` 是否匹配用户输入 `query`（支持大小写不敏感子串、全拼前缀、拼音首字母及中英混输）。
pub fn matches_pinyin(text: &str, query: &str) -> bool {
    let q_raw = query.trim().to_lowercase();
    if q_raw.is_empty() {
        return true;
    }
    let text_lower = text.to_lowercase();
    if text_lower.contains(&q_raw) {
        return true;
    }
    let q_compact: String = q_raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .collect();
    if q_compact.is_empty() {
        return true;
    }

    let tokens = tokenize(&text_lower);
    if tokens.is_empty() {
        return false;
    }
    for start in 0..tokens.len() {
        if match_from(&tokens, start, &q_compact, false) {
            return true;
        }
    }
    false
}

enum Token {
    Ascii(String),
    Hanzi(&'static [&'static str]),
}

fn tokenize(lower_text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut ascii_buf = String::new();
    for ch in lower_text.chars() {
        if ch.is_ascii_alphanumeric() {
            ascii_buf.push(ch);
            continue;
        }
        if !ascii_buf.is_empty() {
            out.push(Token::Ascii(std::mem::take(&mut ascii_buf)));
        }
        if let Some(pys) = hanzi_pinyin(ch) {
            out.push(Token::Hanzi(pys));
        }
    }
    if !ascii_buf.is_empty() {
        out.push(Token::Ascii(ascii_buf));
    }
    out
}

fn match_from(tokens: &[Token], idx: usize, rem: &str, started: bool) -> bool {
    if rem.is_empty() {
        return true;
    }
    if idx >= tokens.len() {
        return false;
    }
    let matched_here = match &tokens[idx] {
        Token::Ascii(word) => {
            if word.starts_with(rem) {
                true
            } else if let Some(rest) = rem.strip_prefix(word.as_str()) {
                match_from(tokens, idx + 1, rest, true)
            } else if let Some(first) = word.chars().next() {
                rem.strip_prefix(first)
                    .is_some_and(|rest| match_from(tokens, idx + 1, rest, true))
            } else {
                false
            }
        }
        Token::Hanzi(candidates) => candidates.iter().any(|&py| {
            if py.starts_with(rem) {
                return true;
            }
            if let Some(rest) = rem.strip_prefix(py) {
                if match_from(tokens, idx + 1, rest, true) {
                    return true;
                }
            }
            py.chars()
                .next()
                .and_then(|initial| rem.strip_prefix(initial))
                .is_some_and(|rest| match_from(tokens, idx + 1, rest, true))
        }),
    };
    if matched_here {
        return true;
    }
    started && match_from(tokens, idx + 1, rem, true)
}

fn hanzi_pinyin(ch: char) -> Option<&'static [&'static str]> {
    Some(match ch {
        '一' => &["yi"],
        '二' => &["er"],
        '三' => &["san"],
        '四' => &["si"],
        '五' => &["wu"],
        '六' => &["liu"],
        '七' => &["qi"],
        '八' => &["ba"],
        '九' => &["jiu"],
        '十' => &["shi"],
        '标' => &["biao"],
        '题' => &["ti"],
        '级' => &["ji"],
        '段' => &["duan"],
        '落' => &["luo"],
        '正' => &["zheng"],
        '文' => &["wen"],
        '本' => &["ben"],
        '字' => &["zi"],
        '体' => &["ti"],
        '号' => &["hao"],
        '大' => &["da"],
        '小' => &["xiao"],
        '中' => &["zhong"],
        '表' => &["biao"],
        '格' => &["ge"],
        '公' => &["gong"],
        '式' => &["shi"],
        '数' => &["shu"],
        '学' => &["xue"],
        '流' => &["liu"],
        '程' => &["cheng"],
        '图' => &["tu"],
        '片' => &["pian"],
        '画' => &["hua"],
        '布' => &["bu"],
        '导' => &["dao"],
        '思' => &["si"],
        '维' => &["wei"],
        '续' => &["xu"],
        '写' => &["xie"],
        '总' => &["zong"],
        '结' => &["jie"],
        '头' => &["tou"],
        '脑' => &["nao"],
        '风' => &["feng"],
        '暴' => &["bao"],
        '润' => &["run"],
        '色' => &["se"],
        '扩' => &["kuo"],
        '翻' => &["fan"],
        '译' => &["yi"],
        '摘' => &["zhai"],
        '要' => &["yao"],
        '改' => &["gai"],
        '智' => &["zhi"],
        '能' => &["neng"],
        '助' => &["zhu"],
        '手' => &["shou"],
        '列' => &["lie"],
        '无' => &["wu"],
        '序' => &["xu"],
        '有' => &["you"],
        '待' => &["dai"],
        '办' => &["ban"],
        '任' => &["ren"],
        '务' => &["wu"],
        '清' => &["qing"],
        '单' => &["dan", "shan"],
        '勾' => &["gou"],
        '选' => &["xuan"],
        '引' => &["yin"],
        '用' => &["yong"],
        '代' => &["dai"],
        '码' => &["ma"],
        '块' => &["kuai"],
        '行' => &["hang", "xing"],
        '内' => &["nei"],
        '分' => &["fen"],
        '隔' => &["ge"],
        '割' => &["ge"],
        '线' => &["xian"],
        '高' => &["gao"],
        '亮' => &["liang"],
        '折' => &["zhe"],
        '叠' => &["die"],
        '展' => &["zhan"],
        '开' => &["kai"],
        '收' => &["shou"],
        '起' => &["qi"],
        '链' => &["lian"],
        '接' => &["jie"],
        '网' => &["wang"],
        '页' => &["ye"],
        '址' => &["zhi"],
        '互' => &["hu"],
        '动' => &["dong"],
        '演' => &["yan"],
        '示' => &["shi"],
        '脚' => &["jiao"],
        '按' => &["an"],
        '钮' => &["niu"],
        '对' => &["dui"],
        '象' => &["xiang"],
        '卡' => &["ka"],
        '嵌' => &["qian"],
        '入' => &["ru"],
        '插' => &["cha"],
        '添' => &["tian"],
        '加' => &["jia"],
        '新' => &["xin"],
        '建' => &["jian"],
        '创' => &["chuang"],
        '粗' => &["cu"],
        '斜' => &["xie"],
        '下' => &["xia"],
        '划' => &["hua"],
        '删' => &["shan"],
        '除' => &["chu"],
        '颜' => &["yan"],
        '背' => &["bei"],
        '景' => &["jing"],
        '齐' => &["qi"],
        '左' => &["zuo"],
        '右' => &["you"],
        '居' => &["ju"],
        '刷' => &["shua"],
        '属' => &["shu"],
        '性' => &["xing"],
        '栏' => &["lan"],
        '签' => &["qian"],
        '别' => &["bie"],
        '名' => &["ming"],
        '状' => &["zhuang"],
        '态' => &["tai"],
        '日' => &["ri"],
        '期' => &["qi"],
        '时' => &["shi"],
        '间' => &["jian"],
        '复' => &["fu"],
        '习' => &["xi"],
        '制' => &["zhi"],
        '粘' => &["nian"],
        '贴' => &["tie"],
        '剪' => &["jian"],
        '切' => &["qie"],
        '撤' => &["che"],
        '销' => &["xiao"],
        '重' => &["chong", "zhong"],
        '做' => &["zuo"],
        '草' => &["cao"],
        '稿' => &["gao"],
        '完' => &["wan"],
        '成' => &["cheng"],
        '归' => &["gui"],
        '档' => &["dang"],
        '进' => &["jin"],
        '评' => &["ping"],
        '论' => &["lun"],
        '批' => &["pi"],
        '注' => &["zhu"],
        '提' => &["ti"],
        '醒' => &["xing"],
        '警' => &["jing"],
        '告' => &["gao"],
        '信' => &["xin"],
        '息' => &["xi"],
        '错' => &["cuo"],
        '误' => &["wu"],
        '搜' => &["sou"],
        '索' => &["suo"],
        '查' => &["cha"],
        '找' => &["zhao"],
        '替' => &["ti"],
        '换' => &["huan"],
        '模' => &["mo"],
        '板' => &["ban"],
        '出' => &["chu"],
        '音' => &["yin"],
        '频' => &["pin"],
        '视' => &["shi"],
        '件' => &["jian"],
        '附' => &["fu"],
        '录' => &["lu"],
        '纲' => &["gang"],
        '目' => &["mu"],
        '树' => &["shu"],
        '子' => &["zi"],
        '上' => &["shang"],
        '移' => &["yi"],
        '转' => &["zhuan"],
        '为' => &["wei"],
        '多' => &["duo"],
        '据' => &["ju"],
        '库' => &["ku"],
        '双' => &["shuang"],
        '向' => &["xiang"],
        '知' => &["zhi"],
        '识' => &["shi"],
        '墨' => &["mo"],
        '池' => &["chi"],
        '笔' => &["bi"],
        '记' => &["ji"],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_initials_full_pinyin_and_mixed_queries() {
        assert!(matches_pinyin("表格", "bg"));
        assert!(matches_pinyin("表格", "biaoge"));
        assert!(matches_pinyin("表格", "biaog"));
        assert!(matches_pinyin("数学公式", "gs"));
        assert!(matches_pinyin("数学公式", "sxgs"));
        assert!(matches_pinyin("数学公式", "gongshi"));
        assert!(matches_pinyin("流程图 (Mermaid)", "lct"));
        assert!(matches_pinyin("流程图 (Mermaid)", "mermaid"));
        assert!(matches_pinyin("AI 续写", "ai"));
        assert!(matches_pinyin("AI 续写", "xx"));
        assert!(matches_pinyin("AI 总结", "zj"));
        assert!(matches_pinyin("AI 头脑风暴", "tnfb"));
        assert!(matches_pinyin("AI 头脑风暴", "naobao"));
        assert!(!matches_pinyin("表格", "xyz"));
    }
}
