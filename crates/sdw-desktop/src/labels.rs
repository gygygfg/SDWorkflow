//! Rune 系统菜单与无障碍标签的中文文案。

pub fn chinese_label(label: rune::Label<'_>) -> Option<String> {
    Some(
        match label {
            rune::Label::Cut => "剪切",
            rune::Label::Copy => "复制",
            rune::Label::Paste => "粘贴",
            rune::Label::SelectAll => "全选",
            rune::Label::Undo => "撤销",
            rune::Label::Redo => "重做",
            rune::Label::LearnSpelling => "添加到词典",
            rune::Label::NoGuesses => "没有拼写建议",
            rune::Label::Spellcheck => "拼写检查",
            rune::Label::SpellcheckLanguages => "拼写检查语言",
            rune::Label::Menu("Edit") => "编辑",
            rune::Label::Menu("Window") => "窗口",
            rune::Label::Minimize => "最小化",
            rune::Label::Maximize => "最大化",
            rune::Label::Restore => "还原",
            rune::Label::Zoom => "缩放",
            rune::Label::Close => "关闭",
            rune::Label::BringAllToFront => "前置全部窗口",
            rune::Label::StartDictation => "开始听写",
            rune::Label::EmojiAndSymbols => "表情符号",
            rune::Label::SpellingAndGrammar => "拼写和语法",
            rune::Label::CheckSpellingWhileTyping => "键入时检查拼写",
            rune::Label::Substitutions => "文本替换建议",
            rune::Label::SmartQuotes => "智能引号",
            rune::Label::SmartDashes => "智能破折号",
            rune::Label::TextReplacement => "文本替换",
            rune::Label::About(name) => return Some(format!("关于 {name}")),
            rune::Label::Services => "服务",
            rune::Label::Hide(name) => return Some(format!("隐藏 {name}")),
            rune::Label::HideOthers => "隐藏其他",
            rune::Label::ShowAll => "全部显示",
            rune::Label::Quit(name) => return Some(format!("退出 {name}")),
            rune::Label::MoreNestedLines(lines) => {
                return Some(format!("另有 {lines} 行嵌套内容"));
            }
            rune::Label::OpenLink => "打开链接",
            rune::Label::CopyLink => "复制链接",
            rune::Label::SaveImageAs => "图片另存为…",
            rune::Label::CopyImage => "复制图片",
            rune::Label::CopyImageAddress => "复制图片地址",
            rune::Label::Clear => "清除",
            rune::Label::CloseTab => "关闭标签页",
            rune::Label::Working => "工作中",
            rune::Label::NeedsAttention => "需要处理",
            rune::Label::Unread => "未读",
            rune::Label::Failed => "失败",
            rune::Label::Saved => "已保存",
            rune::Label::Loading => "加载中",
            rune::Label::Search(None) => "搜索",
            rune::Label::Search(Some(name)) => return Some(format!("搜索 {name}")),
            rune::Label::ZoomIn => "放大",
            rune::Label::ZoomOut => "缩小",
            rune::Label::ZoomToFit => "适应窗口",
            rune::Label::ContextMenu => "上下文菜单",
            rune::Label::MoveUp => "上移",
            rune::Label::MoveDown => "下移",
            rune::Label::PreviousMatch => "上一个匹配",
            rune::Label::NextMatch => "下一个匹配",
            rune::Label::NoMatches => "没有匹配项",
            rune::Label::MatchCount(current, total) => {
                return Some(format!("第 {current} 个，共 {total} 个"));
            }
            rune::Label::ExpandFold(line) => return Some(format!("展开第 {line} 行折叠")),
            rune::Label::CollapseFold(line) => return Some(format!("折叠第 {line} 行")),
            rune::Label::Language(_) | rune::Label::Key(_) | rune::Label::Menu(_) => {
                return None;
            }
            _ => return None,
        }
        .to_owned(),
    )
}

pub fn configure() {
    rune::labels::set_locale("zh-CN");
    rune::set_labels(chinese_label);
}
