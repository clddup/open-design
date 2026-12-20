use super::*;
use cpui_icons::IconName;

pub const MAX_ICONS: usize = 64;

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
