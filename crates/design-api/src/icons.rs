use super::*;
use cpui_icons::IconName;
use design_core::MAX_COORD;

pub const MAX_ICONS: usize = 64;

// Expose a small, stable vocabulary rather than injecting the whole catalog into each turn.
macro_rules! symbols {
    ($($name:ident),+ $(,)?) => {
        #[derive(Serialize, Deserialize, JsonSchema, Debug, Clone, Copy)]
        #[serde(rename_all = "snake_case")]
        pub enum Symbol { $($name),+ }

        impl Symbol {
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

#[derive(Serialize, Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct IconPlacement {
    pub icon: Symbol,
    pub id: String,
    /// An existing container or a container in changes.put.
    pub parent: String,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub x: f32,
    #[schemars(range(min = -MAX_COORD, max = MAX_COORD))]
    pub y: f32,
    pub z: i32,
    /// Positive integer side of the square in design units.
    pub size: std::num::NonZeroU16,
    /// #RRGGBB or #RRGGBBAA
    pub fill: String,
}

#[test]
fn advertised_icons_decode_as_standalone_edits() {
    use serde_json::json;
    let edit = TOOLS.iter().find(|t| t.name == "edit").unwrap();
    let icons = &edit.parameters["properties"]["icons"];
    assert_eq!(icons["maxItems"], MAX_ICONS);
    let fields = &icons["items"]["properties"];
    assert_eq!(fields["size"]["minimum"].as_f64(), Some(1.));
    let names = fields["icon"]["enum"].as_array().unwrap();
    assert!(names.contains(&json!("eye")));
    for name in names {
        let call = json!({"changes":{},"icons":[{
            "id":"symbol","icon":name,"parent":"board","size":20,
            "x":0,"y":0,"z":1,"fill":"#000000"
        }]});
        let Tool::Edit { icons, .. } = Tool::parse("edit", call).unwrap() else {
            panic!("expected edit");
        };
        assert_eq!(json!(icons[0].icon), *name);
    }
}
