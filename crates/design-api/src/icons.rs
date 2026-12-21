use super::*;
use cpui_icons::IconName;

pub const MAX_ICONS: usize = 64;

#[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IconSource {
    Local,
    Iconify,
}

/// Search the local icon catalog without exposing the whole catalog to a model.
/// The caller controls the page size; the returned total is the number of matches.
pub fn search_icons(query: Option<&str>, limit: usize) -> (Vec<Symbol>, usize) {
    let keyword = query
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .replace([' ', '-'], "_");
    let mut names: Vec<_> = Symbol::ALL
        .iter()
        .copied()
        .filter(|icon| {
            let aliases = aliases(*icon);
            serde_json::to_value(icon)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .is_some_and(|name| name.contains(&keyword))
                || aliases.contains(&keyword)
        })
        .collect();
    let total = names.len();
    if !keyword.is_empty()
        && let Some(index) = names.iter().position(|icon| {
            serde_json::to_value(icon)
                .ok()
                .and_then(|value| value.as_str().map(|name| name == keyword))
                .unwrap_or(false)
        })
    {
        names[..=index].rotate_right(1);
    }
    names.truncate(limit);
    (names, total)
}

fn aliases(icon: Symbol) -> &'static str {
    match icon {
        Symbol::Lock | Symbol::ShieldCheck | Symbol::Key => "security password auth 安全 密码",
        Symbol::User | Symbol::Users | Symbol::UserPlus => "person account 用户",
        Symbol::Search => "find magnifier 搜索",
        Symbol::Trash => "delete remove 删除",
        Symbol::Settings => "gear preferences 设置",
        _ => "",
    }
}

// Expose a small, stable vocabulary rather than injecting the whole catalog into each turn.
macro_rules! symbols {
    ($($name:ident),+ $(,)?) => {
        #[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, Copy)]
        #[serde(rename_all = "snake_case")]
        pub enum Symbol { $($name),+ }

        impl Symbol {
            pub const ALL: &[Self] = &[$(Self::$name),+];
            pub fn source(self) -> IconName {
                match self { $(Self::$name => IconName::$name),+ }
            }
        }
    };
}

symbols! {
    ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ArrowUpRight, Bell, Bookmark, Calendar,
    Camera, Check, ChevronDown, ChevronLeft, ChevronRight, ChevronUp, Clipboard,
    Clock, Close, Cloud, Code, Compass, Copy, CreditCard, Database, Download, Edit,
    ExternalLink, Eye, EyeOff, File, Filter, Folder, Globe, Heart, Help, Home, Image,
    Info, Key, Layers, Link, Lock, LogIn, LogOut, Mail, MapPin, Menu, MessageCircle,
    Mic, Minus, Moon, More, Paperclip, Phone, Play, Plus, Refresh, Search, Send,
    Settings, Share, ShieldCheck, ShoppingCart, Sparkle, Star, Sun, Trash, Upload,
    User, UserPlus, Users, Wallet,
}
