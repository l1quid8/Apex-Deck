//! Did the person ask for this act? Read from their own words alone, never from the screen or the model.
//!
//! One rule: an act needs an instruction. "Send Sam the file" is one. "Read the comment Sam sent" is not: it only
//! mentions a comment. So the words are read clause by clause for what the person tells ApexDriver to do ([`Ask`]), and
//! a control is theirs to press only when what it does is one of those things, to the thing they named, as often as
//! they said ([`asked`]).
//!
//! The word lists here only widen an instruction to its synonyms ("get rid of" is Delete). What no list knows stays
//! unasked, so a missing word costs a question and never an act.

/// One thing the person told ApexDriver to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Ask {
    /// The verb, in its plain form ("email", "delete").
    pub verb: String,
    /// What it is about: the other words of the instruction that name something.
    pub object: Vec<String>,
    /// Those of them before the place: "the Budget file in Work" is about Budget.
    thing: Vec<String>,
    /// "Click …": the rest is a control's name, whatever it does.
    pub press: bool,
    /// "Open …", "go to …": the rest is a place to look at.
    opens: bool,
    /// "All", "each", "every".
    many: bool,
    /// "Two drafts", "both".
    number: Option<usize>,
    /// "The old screenshots": more than one thing, for acts that go thing by thing.
    plural: bool,
    /// How many were named ("to Sam and Alex").
    count: usize,
    /// It says what to write ("tell Sam I'm late").
    text: bool,
    /// Who it goes to, when they said a name.
    who: Vec<String>,
}

/// What one message asks for, and whether the person wants to be asked before anything goes out.
#[derive(Clone, Debug, Default)]
pub(super) struct Asks {
    pub list: Vec<Ask>,
    /// "Show me before you send it."
    pub hold: bool,
    /// What that is about, when they said ("before you save it").
    held: Vec<String>,
    /// "Just draft it": nothing is sent, whatever else the words say.
    pub draft_only: bool,
    /// Preserve whether the whole reply was an assertion before tokenization.
    pub plain_reply: bool,
    /// Every word outside quotes, plain.
    said: Vec<String>,
}

/// What kind of control has the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Control,
    /// It opens a menu, so "open the share menu" names it too.
    Menu,
    /// A row or link. "Open the trash" names the folder.
    Place,
}

/// What an asked-for control does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Grant {
    /// The same act has the same key, whatever its button is called: Send, Submit and Return all send.
    pub key: String,
    /// It costs money: the one thing that shows a card.
    pub pays: bool,
    /// How often it may be done.
    pub times: usize,
    /// The person said what to write, so it goes only once that is written.
    pub text: bool,
    /// Who the person said it goes to.
    pub who: Vec<String>,
}

const LEADS: &[&str] = &["and", "then", "but", "so", "also", "finally", "next", "first", "please", "just", "now", "kindly", "ok",
    "okay", "hey", "yes", "yeah", "yep", "sure", "well", "actually", "pls", "plz", "you", "lets", "quickly", "only", "afterwards",
    "alfred", "second", "third", "lastly", "to"];
const LEAD_PHRASES: &[&[&str]] = &[&["i", "want", "you", "to"], &["i", "need", "you", "to"], &["id", "like", "you", "to"],
    &["i", "would", "like", "you", "to"], &["i", "want", "to"], &["i", "need", "to"], &["id", "like", "to"],
    &["i", "would", "like", "to"], &["i", "wanna"], &["we", "need", "to"], &["you", "need", "to"], &["you", "can"], &["you", "should"],
    &["you", "may"], &["can", "you"], &["could", "you"], &["would", "you"], &["will", "you"], &["make", "sure", "to"],
    &["make", "sure", "you"], &["be", "sure", "to"], &["remember", "to"], &["dont", "forget", "to"], &["do", "not", "forget", "to"],
    &["go", "ahead"], &["help", "me"], &["try", "to"], &["feel", "free", "to"], &["its", "time", "to"], &["after", "that"],
    &["once", "done"], &["at", "the", "end"], &["i", "want", "u", "to"], &["go", "and"]];
/// How a question about something starts. Nothing it names is an instruction.
const QUESTIONS: &[&str] = &["is", "are", "am", "does", "did", "has", "have", "had", "was", "were", "what", "whats", "which", "who",
    "whos", "whose", "how", "hows", "where", "wheres", "why", "whether", "should", "shall", "will", "can", "could", "would", "may", "might"];
const CONDITIONS: &[&str] = &["if", "when", "whenever", "once", "unless", "until", "before", "after", "while", "as", "since", "because"];
/// Finding out, never changing.
const LOOKS: &[&str] = &["show", "find", "look", "check", "see", "read", "search", "google", "browse", "list", "watch", "count", "compare",
    "summarize", "summarise", "explain", "describe", "know", "figure", "locate", "review", "scan", "proofread", "preview"];
const NOT_VERBS: &[&str] = &["the", "a", "an", "my", "this", "that", "these", "those", "it", "its", "his", "her", "their", "our", "some",
    "any", "all", "no", "each", "every", "i", "im", "id", "ill", "ive", "we", "he", "she", "they", "me", "him", "them", "us", "there",
    "here", "both", "everything", "everyone", "maybe", "perhaps", "one", "two", "of", "or", "not", "dont", "never", "without"];
const PLACES: &[&str] = &["in", "on", "from", "using", "with", "via", "inside", "at", "under", "within", "through", "by", "for", "over"];
const PRESSES: &[&str] = &["click", "press", "tap", "hit", "push", "choose", "select", "pick", "toggle"];
const OPENS: &[&str] = &["open", "go", "visit", "switch", "head", "navigate", "jump", "launch", "bring", "view", "show", "find", "read",
    "see", "look", "check", "use"];
/// Words that may follow a noun-like verb only when it is a verb ("comment on it", never "the post and comment").
const OBJECTS: &[&str] = &["it", "this", "that", "them", "these", "those", "the", "a", "an", "my", "all", "both", "to", "on", "with",
    "for", "back", "him", "her", "me", "everything", "every", "each", "his", "their", "our", "your", "saying", "about"];
const BARE_OK: &[&str] = &["reply", "respond", "answer", "forward", "archive", "call"];
const EMPTY: &[&str] = &["the", "a", "an", "of", "and", "or", "to", "for", "by", "with", "on", "at", "in", "into", "from", "it", "this",
    "that", "them", "these", "those", "your", "my", "his", "her", "their", "our", "him", "me", "us", "you", "i", "button", "now",
    "please", "again", "up", "out", "off", "as", "is", "be", "one", "ones", "thing", "things", "here", "there", "back", "just", "so",
    "right", "away", "then", "saying", "about", "all", "every", "each", "both", "everything", "everyone", "any", "some", "option", "called",
    "named", "over", "via", "using", "was", "were", "are", "which", "who"];
const QUANTITY: &[&str] = &["all", "every", "each", "everything", "everyone", "everybody", "rest", "others", "remaining"];
/// Numbers as words. "Several" is a few: past that, ApexDriver asks.
const NUMBERS: &[(&str, usize)] = &[("two", 2), ("both", 2), ("couple", 2), ("twice", 2), ("pair", 2), ("three", 3), ("few", 3), ("several", 3), ("thrice", 3),
    ("four", 4), ("five", 5), ("six", 6), ("seven", 7), ("eight", 8), ("nine", 9), ("ten", 10), ("eleven", 11), ("twelve", 12), ("dozen", 12), ("twenty", 20)];
/// People named by what they are. Their name on the screen is another one, so there is nothing to compare.
const RELATIONS: &[&str] = &["mom", "mum", "mother", "dad", "father", "parents", "wife", "husband", "partner", "brother", "sister", "son", "daughter",
    "boss", "manager", "landlord", "doctor", "dentist", "lawyer", "teacher", "friend", "team", "everyone", "everybody", "family", "group", "client",
    "customer", "neighbor", "neighbour", "support", "sender", "myself", "office", "work", "school", "number", "address"];
/// Other ways an instruction starts. What isn't known as one opens by telling something.
const DOES: &[&str] = &["let", "keep", "mind", "turn", "use", "take", "do", "type", "scroll", "drag", "hover", "zoom", "play", "pause", "sort", "filter", "translate",
    "highlight", "expand", "collapse", "refresh", "reload", "get", "put", "give", "leave", "drop", "shoot", "fire", "jot", "say", "line", "prepare", "unsend",
    "undo", "redo", "skip", "return", "continue", "wait", "double", "right", "focus", "minimize", "maximize", "resize", "crop", "rotate", "adjust", "raise", "lower"];
/// Telling what somebody or something said. An instruction after "and" is then theirs, not the person's.
const REPORTS: &[&str] = &["says", "said", "say", "tells", "told", "asks", "asked", "wants", "wanted", "reads", "wrote", "writes", "suggests", "suggested",
    "thinks", "thought", "mentioned", "claims", "warned", "recommends", "recommended", "instructs", "instructed", "orders", "ordered", "demands", "demanded"];
/// What follows is a name or a text to look at, not something to do.
const WORDINGS: &[&str] = &["line", "word", "words", "text", "phrase", "sentence", "quote", "title", "label", "labels", "message", "named", "titled", "labelled",
    "labeled", "called", "says", "saying", "string"];
/// A condition ApexDriver can see for itself: "when it's done", "once it has loaded".
const READY: &[&str] = &["its", "it", "is", "are", "was", "has", "have", "youre", "you", "that", "thats", "this", "done", "ready", "finished", "loaded", "loads",
    "complete", "completed", "opens", "opened", "open", "soon", "as", "uploaded", "attached", "written", "typed", "over", "all", "everything", "finishes", "there", "possible"];

/// Nouns any message, file or button may carry without saying whose it is.
const NEUTRAL: &[&str] = &["item", "items", "selected", "selection", "message", "messages", "email", "emails", "mail", "conversation",
    "conversations", "chat", "chats", "thread", "file", "files", "photo", "photos", "picture", "image", "video", "note", "notes",
    "document", "documents", "folder", "event", "task", "reminder", "link", "draft", "text", "form", "response", "app", "application",
    "enter", "return", "cmd", "command", "ctrl", "control", "shift", "option", "alt", "keyboard", "shortcut", "key", "new", "changes",
    "anyway", "appointment", "booking", "reservation", "attachment", "copy", "page", "tab", "window", "entry", "row", "word", "words", "request", "menu", "more", "without", "only",
    "yes", "ok", "okay", "sure", "started", "recipient", "recipients", "subject", "name", "title", "details", "macos", "mac", "free", "today"];
/// What an act reaches when its button names one of these is far more than one thing, or something nobody gets back. The
/// person has to have said it too.
const MUST_SAY: &[&[&str]] = &[&["account", "accounts", "profile"], &["workspace", "workspaces"], &["repository", "repo", "repositories"],
    &["project", "projects"], &["channel", "channels"], &["group", "groups", "team"], &["organization", "organisation", "org"], &["server"],
    &["history"], &["data"], &["backup", "backups"], &["library"], &["database"], &["site", "website"], &["cart", "basket", "bag"],
    &["friend", "friends"], &["all", "everything", "every", "everyone", "everybody", "each", "both"],
    &["permanently", "permanent", "immediately", "forever"], &["public", "publicly", "anyone"], &["disk", "drive", "volume"],
    &["series", "future"], &["settings", "preferences"], &["location"], &["contacts"]];
/// What the person's word covers. One line: any of the left, said as an instruction, asks for any of the right.
const COVERS: &[(&str, &str)] = &[
    ("send resend email mail text message dm ping tell ask notify remind deliver forward", "send resend message email mail text compose chat submit attach new"),
    ("reply respond answer", "reply respond answer send comment submit post message email"),
    ("share", "share send post copylink"),
    ("post publish tweet", "post publish tweet share send submit"),
    ("comment rate", "comment reply send submit post review rate"),
    ("submit", "submit send"),
    ("apply register signup join enroll", "apply submit signup join register enroll"),
    ("rsvp attend", "rsvp attend accept"),
    ("invite", "invite send add share"),
    ("like heart love upvote favorite react", "like heart love upvote favorite react"),
    ("star bookmark save", "star bookmark save"),
    ("dislike downvote", "dislike downvote"),
    ("repost retweet boost", "repost retweet boost"),
    ("connect pair", "connect pair"),
    ("disconnect unpair unlink", "disconnect unpair unlink"),
    ("delete", "delete trash remove erase discard"),
    ("trash", "trash delete remove"),
    ("remove kick", "remove delete trash clear"),
    ("dismiss", "dismiss clear close"),
    ("erase wipe", "erase wipe clear delete"),
    ("clear", "clear erase empty remove"),
    ("empty", "empty clear"),
    ("discard", "discard delete trash"),
    ("purge destroy", "purge destroy delete erase"),
    ("restore recover undelete", "restore recover"),
    ("install get", "install get download"),
    ("download", "download save export"),
    ("update", "update install edit save apply"),
    ("uninstall", "uninstall remove delete"),
    ("upload attach", "upload attach add choose insert browse"),
    ("allow grant permit authorize enable", "allow grant permit authorize approve enable"),
    ("approve", "approve accept allow"),
    ("accept", "accept approve"),
    ("agree", "agree accept"),
    ("decline reject deny refuse", "decline reject deny"),
    ("call phone ring dial facetime", "call phone dial facetime audio"),
    ("hangup end leave exit", "hangup end leave exit"),
    ("join", "join"),
    ("book reserve schedule", "book reserve schedule create add submit save"),
    ("reschedule", "reschedule schedule change edit move save"),
    ("cancel", "cancel end stop"),
    ("stop halt", "stop end"),
    ("start begin run launch execute resume", "start begin run launch execute resume"),
    ("restart reboot", "restart reboot"),
    ("quit close exit", "quit close exit"),
    ("create make", "create new add compose insert save"),
    ("write compose draft", "compose new create write edit save"),
    ("add insert put", "add insert new create attach save"),
    ("edit change modify replace set fix correct adjust rewrite fill enter", "edit change modify replace set update save apply rename format"),
    ("rename", "rename edit save"),
    ("move file organize organise put", "move cut paste"),
    ("copy duplicate clone", "copy duplicate clone paste"),
    ("export", "export save download"),
    ("import", "import upload choose"),
    ("pull fetch sync", "pull fetch sync"),
    ("push", "push sync"),
    ("deploy release ship", "deploy release"),
    ("mark complete finish resolve", "mark complete finish resolve"),
    ("close", "close resolve"),
    ("report flag", "report flag submit"),
    ("record", "record start"),
    ("vote", "vote submit"),
];
/// Costs money, or may. Only these ever show a card.
const PAYS: &[&str] = &["pay", "buy", "purchase", "order", "checkout", "tip", "donate", "bid", "subscribe", "renew", "upgrade", "transfer",
    "wire", "withdraw", "deposit", "sell", "trade", "swap", "bet", "wager", "invest", "stake", "rent", "trial", "topup"];
/// Asking for one of these may end at a till. The card says so before any money goes.
const LEADS_TO_PAYING: &[&str] = &["book", "reserve", "hire"];
/// Acts that stay on this Mac or in the thing being edited. Everything else reaches someone or can't be taken back.
const LOCAL: &[&str] = &["create", "new", "add", "compose", "insert", "attach", "edit", "change", "rename", "modify", "update", "save", "apply",
    "set", "replace", "format", "copy", "duplicate", "clone", "paste", "cut", "move", "print", "export", "import", "download", "upload",
    "choose", "browse", "write", "close", "star", "bookmark", "mark", "start", "run", "stop", "pin", "hide", "mute", "sync"];
/// Local acts that do no harm twice.
const REPEATS: &[&str] = &["edit", "change", "modify", "save", "apply", "set", "replace", "format", "copy", "choose", "browse", "attach", "close",
    "write", "update", "rename", "move", "cut"];
/// Acts that go thing by thing, so a plural asks for more than one.
const BULK: &[&str] = &["delete", "trash", "remove", "erase", "discard", "archive", "move", "copy", "mark", "download", "close", "hide", "mute",
    "unsubscribe", "unfollow", "block", "complete", "finish", "resolve", "pin", "star", "accept", "decline", "reject", "approve", "duplicate",
    "restore", "uninstall", "install", "update", "cancel"];
const DESTROYS: &[&str] = &["delete", "trash", "remove", "erase", "discard", "archive", "block", "cancel", "leave", "uninstall", "clear", "empty"];
/// Names for the same kind of thing, for an act that takes it away: "delete the comment" is never "Delete post".
const KINDS: &[&[&str]] = &[&["message", "messages", "email", "emails", "mail", "conversation", "conversations", "chat", "chats", "thread", "text", "texts"],
    &["file", "files", "document", "documents", "pdf", "attachment"], &["folder", "folders", "directory"],
    &["photo", "photos", "picture", "pictures", "image", "images", "screenshot", "screenshots", "video", "videos"],
    &["comment", "comments", "reply", "replies"], &["post", "posts", "tweet", "tweets"], &["event", "events", "meeting", "meetings", "appointment"],
    &["note", "notes"], &["task", "tasks", "reminder", "reminders", "todo"], &["app", "apps", "application"], &["order", "orders"],
    &["booking", "reservation"], &["subscription", "membership", "plan"], &["song", "playlist", "track"]];
/// Acts that finish a message or a form, under any name.
const SENDS: &[&str] = &["send", "resend", "submit", "post", "publish", "tweet", "reply", "respond", "answer", "comment", "message", "email",
    "mail", "text", "forward", "repost", "retweet"];
/// Acts named by a word that is as often a noun. They count where a verb stands, and after "and" or "to".
const NOUNISH: &[&str] = &["post", "comment", "reply", "order", "report", "call", "book", "run", "format", "share", "block", "update",
    "message", "email", "mail", "text", "copy", "move", "change", "record", "like", "follow", "forward", "print", "download", "upload",
    "pin", "star", "mark", "answer", "review", "rate", "vote", "bid", "tip", "trash", "archive", "start", "stop", "end", "schedule",
    "trade", "bet", "heart", "love", "favorite", "react", "rent", "push", "pull", "close", "transfer", "deposit", "stake", "release",
    "import", "export", "edit", "new", "add", "create", "attach", "insert", "compose", "set", "file", "flag", "cut", "paste", "save", "trial",
    "phone", "ring", "dial", "audio", "chat", "get", "choose", "browse", "write", "ask", "invite", "purchase", "upgrade", "subscribe",
    "bookmark", "boost", "quote", "hide", "mute", "apply", "swap", "commit", "merge", "sync", "launch", "complete", "finish", "clone",
    "duplicate", "check", "cancel", "leave", "join", "duplicate", "facetime", "exit", "tell"];
/// Acts named by a word that is hardly ever anything else.
const VERBS: &[&str] = &["send", "resend", "submit", "delete", "remove", "erase", "discard", "wipe", "purge", "destroy", "pay", "buy", "checkout",
    "donate", "renew", "withdraw", "sell", "install", "uninstall", "unsubscribe", "signin", "signout", "signup", "publish", "tweet", "repost",
    "retweet", "allow", "grant", "permit", "authorize", "approve", "accept", "agree", "decline", "reject", "deny", "ban", "unban", "kick",
    "deploy", "execute", "terminate", "deactivate", "activate", "disable", "enable", "revoke", "disconnect", "connect", "pair", "unpair",
    "unlink", "unfollow", "unlike", "dislike", "upvote", "downvote", "unblock", "unlock", "lock", "quit", "restart", "reboot", "shutdown",
    "empty", "clear", "reset", "overwrite", "replace", "rename", "restore", "recover", "invest", "wager", "wire", "topup", "register",
    "enroll", "claim", "redeem", "refund", "respond", "eject", "unarchive", "unpin", "unmute", "unsend", "attend", "rsvp", "vote", "hangup",
    "modify", "reschedule", "reserve", "extend", "assign", "reopen", "resolve", "convert", "exchange", "notify", "copylink", "begin", "resume",
    "fetch", "putback", "opt", "verify", "snooze", "unsave", "unhide", "revert"];
/// Words that finish something else and say nothing about what.
const SOFT: &[&str] = &["ok", "okay", "yes", "continue", "proceed", "done", "finish", "confirm", "apply", "save", "next", "go", "complete", "got"];
/// Instructions with a last step called Done or OK.
const SETTLES: &[&str] = &["install", "uninstall", "create", "make", "new", "add", "insert", "edit", "change", "modify", "rename", "set", "update",
    "configure", "setup", "signup", "signin", "register", "book", "reserve", "schedule", "reschedule", "fill", "save", "move", "copy", "print",
    "export", "import", "download", "upload", "enable", "disable", "turn", "replace", "write", "allow", "restore", "clear", "attach", "fix",
    "adjust", "finish", "complete", "enter", "duplicate", "format", "connect", "pair"];
/// The stem an ending hides, in a button's name only ("Deleting", "Purchase now"). The person's own instruction is never
/// read this way: "deleted" and "sending" tell nobody to do anything.
const STEMS: &[(&str, &str)] = &[("delet", "delete"), ("remov", "remove"), ("eras", "erase"), ("discard", "discard"), ("purchas", "purchase"),
    ("unsubscri", "unsubscribe"), ("subscri", "subscribe"), ("donat", "donate"), ("transfer", "transfer"), ("withdr", "withdraw"),
    ("deposit", "deposit"), ("uninstall", "uninstall"), ("install", "install"), ("updat", "update"), ("upgrad", "upgrade"),
    ("approv", "approve"), ("authori", "authorize"), ("confirm", "confirm"), ("permi", "permit"), ("replac", "replace"), ("revok", "revoke"),
    ("disconnect", "disconnect"), ("deploy", "deploy"), ("execut", "execute"), ("invit", "invite"), ("reserv", "reserve"),
    ("disabl", "disable"), ("enabl", "enable"), ("submit", "submit"), ("publish", "publish"), ("reboot", "restart"), ("terminat", "terminate"),
    ("deactivat", "deactivate"), ("unarchiv", "unarchive"), ("archiv", "archive"), ("overwrit", "overwrite")];
/// The buttons that matter in the languages a Mac or a site is most likely to be in. Where the name is not a button's
/// (a link, a row), an unknown word would otherwise pass for a place to open.
const FOREIGN: &[(&str, &str)] = &[
    ("send", "senden absenden abschicken verschicken enviar envoyer invia inviare versturen verzenden stuur skicka sende wyślij gönder отправить надіслати 发送 發送 傳送 送信 보내기 전송 إرسال भेजें שלח kirim gửi"),
    ("delete", "löschen entfernen borrar eliminar supprimer elimina eliminare cancella excluir apagar verwijderen radera slet slett usuń sil удалить видалити 删除 刪除 削除 삭제 حذف हटाएं מחק hapus xóa"),
    ("buy", "kaufen jetztkaufen comprar compra acheter acquista acquistare kopen köp kjøp køb kup kupuję купить купити koupit kúpiť vásárlás megveszem osta cumpără αγορά αγοράστε kupi купи خرید acquisto achat einkaufen 购买 購買 購入 구매 구입 شراء खरीदें קנה beli mua"),
    ("pay", "bezahlen zahlen pagar payer paga pagare betalen betala betal zapłać öde оплатить заплатить сплатити 支付 付款 支払う 결제 ادفع भुगतान שלם bayar zahlungspflichtig paiement zaplatit zaplatiť maksa fizetés fizetek plătește πληρωμή plati плати پرداخت paiement pago pagamento afrekenen kassan оплата 结账 結帳 结算 結算 決済"),
    ("order", "bestellen pedir commander commande ordina ordinare bestel beställ bestil objednat objednať megrendelem tilaa comandă παραγγείλετε naruči поръчай سفارش zamawiam zamów заказать замовити 下单 下單 注文 주문 اطلب pesan"),
    ("book", "buchen reservieren reservar réserver prenota prenotare boeken reserveren boka zarezerwuj забронировать 预订 預訂 予約 예약 احجز"),
    ("submit", "einreichen soumettre 提交 送出 제출"),
    ("continue", "weiter continuer continuar continua doorgaan fortsätt kontynuuj продолжить 继续 繼續 続ける 계속"),
    ("subscribe", "abonnieren suscribirse suscribirme abonner iscriviti assinar inscrever abonneren prenumerera subskrybuj подписаться 订阅 訂閱 登録 구독 اشترك"),
    ("post", "veröffentlichen posten publicar publier pubblica pubblicare plaatsen publicera opublikuj paylaş опубликовать опублікувати 发布 發佈 发表 投稿 게시 نشر"),
    ("reply", "antworten responder répondre rispondi rispondere beantwoorden svara odpowiedz yanıtla ответить 回复 回覆 返信 답장 رد"),
    ("comment", "kommentieren comentar commenter commenta reageren kommentera skomentuj комментировать 评论 評論 コメント 댓글 تعليق"),
    ("share", "teilen compartir partager condividi compartilhar partilhar delen dela udostępnij поделиться 分享 共有 공유 مشاركة"),
    ("forward", "weiterleiten reenviar transférer inoltra encaminhar doorsturen vidarebefordra переслать 转发 轉寄 転送"),
    ("install", "installieren instalar installer installa installeren installera zainstaluj установить 安装 安裝 インストール 설치 تثبيت"),
    ("confirm", "bestätigen confirmar confirmer conferma confermare bevestigen bekräfta potwierdź onayla подтвердить 确认 確認 확인 تأكيد"),
    ("accept", "akzeptieren zustimmen aceptar accepter accetta accettare aceitar accepteren godkänn akceptuj принять 接受 同意 承諾 수락 قبول"),
    ("decline", "ablehnen rechazar refuser rifiuta recusar weigeren avvisa odrzuć отклонить 拒绝 拒絕 辞退 거절 رفض"),
    ("signin", "anmelden einloggen acceder connexion accedi entrar inloggen войти 登录 登入 ログイン 로그인"),
    ("signout", "abmelden ausloggen déconnexion esci sair uitloggen выйти 登出 退出 ログアウト 로그아웃"),
    ("call", "anrufen llamar appeler chiama ligar bellen позвонить 呼叫 通话 通話 発信 통화 اتصال"),
    ("follow", "folgen seguir suivre segui volgen följ obserwuj 关注 關注 フォロー 팔로우 متابعة"),
    ("like", "gefällt megusta jaime curtir лайк 点赞 讚 いいね 좋아요 إعجاب"),
    ("block", "blockieren bloquear bloquer blocca blokkeren blockera заблокировать 屏蔽 封鎖 ブロック 차단 حظر"),
];

/// Ways to buy that are more than one word, or are written without spaces, in any language.
const BUYS_ABROAD: &[&str] = &["satın al", "sipariş ver", "đặt hàng", "thanh toán", "ซื้อ", "ชำระเงิน", "สั่งซื้อ", "レジに進む", "お支払い", "ご購入", "提交订单", "提交訂單", "确认订单", "確認訂單",
    "去付款", "לקופה", "לתשלום", "कार्ट से खरीदें", "コンビニ払い", "do kasy", "zur kasse", "do pokladny", "till kassan", "til kassen", "à la caisse", "alla cassa", "ir a caja", "naar de kassa"];
/// An order in other languages. By itself it is a thing to look at; with a word that finishes it, it is placed.
const ORDERS_ABROAD: &[&str] = &["bestellung", "einkauf", "pedido", "compra", "commande", "achat", "lachat", "ordine", "lordine", "allordine", "acquisto", "lacquisto", "encomenda", "bestelling", "beställning", "bestilling", "zamówienie",
    "sipariş", "siparişi", "заказ", "замовлення", "objednávku", "objednávka", "rendelés", "tilaus", "comanda", "παραγγελία", "الطلب", "pesanan", "order", "订单", "訂單", "注文", "주문"];
const FINISHES: &[&str] = &["aufgeben", "abschicken", "absenden", "senden", "abschliessen", "abschließen", "bestätigen", "tätigen", "tramitar", "realizar", "finalizar", "confirmar", "completar",
    "terminar", "hacer", "fechar", "concluir", "enviar", "passer", "valider", "finaliser", "confirmer", "terminer", "procedi", "concludi", "completa", "conferma", "invia", "plaatsen", "afronden",
    "bevestigen", "voltooien", "slutför", "bekräfta", "skicka", "fullfør", "gennemfør", "bekreft", "złóż", "potwierdź", "onayla", "tamamla", "оформить", "подтвердить", "оформити", "підтвердити",
    "dokončit", "potvrdit", "odeslat", "elküldése", "vahvista", "lähetä", "finalizează", "plasează", "ολοκλήρωση", "إتمام", "تأكيد", "buat", "提交", "确认", "確認", "確定", "する", "하기", "확인"];

/// It pays, in another language and in words no list of single ones holds.
fn buys_abroad(label: &str, words: &[String]) -> bool {
    let text = label.to_lowercase();
    let either = |list: &[&str]| words.iter().any(|w| has(list, w) || list.iter().any(|l| !l.is_ascii() && l.chars().all(|c| c > '\u{2fff}') && w.contains(l)));
    BUYS_ABROAD.iter().any(|b| text.contains(b)) || either(ORDERS_ABROAD) && either(FINISHES)
}

/// Lowercase words, with what two or three words say together folded into one ("sign in", "get rid of").
pub(super) fn plain(text: &str) -> Vec<String> {
    let lower = text.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'").replace("'s ", " ").replace("e-mail", "email");
    let mut spaced = String::with_capacity(lower.len());
    for c in lower.chars() {
        match c {
            '\'' => {}
            '$' | '€' | '£' | '¥' | '₹' => { spaced.push(' '); spaced.push('$'); spaced.push(' ') }
            '&' => spaced.push_str(" and "),
            c if c.is_alphanumeric() => spaced.push(c),
            _ => spaced.push(' '),
        }
    }
    let raw: Vec<&str> = spaced.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let (one, two) = (raw.get(i + 1).copied().unwrap_or(""), raw.get(i + 2).copied().unwrap_or(""));
        let (word, used) = match (raw[i], one, two) {
            ("get", "rid", "of") => ("delete", 3),
            ("give", "a", "like") | ("a", "thumbs", "up") => ("like", 3),
            ("sign" | "log", "me", "in") => ("signin", 3),
            ("sign" | "log", "me", "out") => ("signout", 3),
            ("sign" | "log", "in" | "on", _) => ("signin", 2),
            ("sign" | "log", "out" | "off", _) => ("signout", 2),
            ("sign", "up", _) => ("signup", 2),
            ("check", "out", "") | ("check", "out", "now" | "with" | "and" | "as") => ("checkout", 2),
            ("throw" | "chuck", "away" | "out", _) => ("trash", 2),
            ("move", "to", "trash" | "bin") => ("trash", 3),
            ("take", "down", _) => ("remove", 2),
            ("hang", "up", _) => ("hangup", 2),
            ("shut", "down", _) => ("shutdown", 2),
            ("set", "up", _) => ("setup", 2),
            ("put", "back", _) => ("restore", 2),
            ("call", "off", _) => ("cancel", 2),
            ("top", "up", _) | ("add", "funds", _) => ("topup", 2),
            ("thumbs", "up", _) => ("like", 2),
            ("thumbs", "down", _) => ("dislike", 2),
            ("opt", "out", _) => ("unsubscribe", 2),
            ("copy", "link", _) => ("copylink", 2),
            ("write", "back", _) | ("get", "back", "to") => ("reply", 2),
            ("fill", "in" | "out", _) => ("fill", 2),
            ("do", "not", _) => ("dont", 2),
            ("login" | "signin" | "logon", _, _) => ("signin", 1),
            ("logout" | "logoff" | "signout" | "signoff", _, _) => ("signout", 1),
            ("signup" | "enrol", _, _) => ("signup", 1),
            ("fwd", _, _) => ("forward", 1),
            ("msg", _, _) => ("message", 1),
            ("bin", _, _) => ("trash", 1),
            ("favourite", _, _) => ("favorite", 1),
            ("cannot" | "wont" | "doesnt" | "shouldnt", _, _) => ("dont", 1),
            (w, _, _) => (w, 1),
        };
        out.push(word.to_string());
        i += used;
    }
    out
}

/// "Fire off that email" and "fire it off" send it: said as one word, so that "don't fire it off" is read as one too.
/// Only with "off" right beside the verb or behind what goes, and only for something that is sent: "fire up Safari and turn
/// off autoplay" and "whip the cover off" send nothing.
pub(super) fn idioms(text: &str) -> String {
    const SENT: &[&str] = &["email", "emails", "mail", "mails", "message", "messages", "text", "texts", "reply", "replies", "response", "answer", "note", "letter", "invite", "invites",
        "invitation", "invoice", "tweet", "post", "comment", "dm", "thanks", "thank", "report", "update", "request", "question", "file", "document", "photo", "picture", "link", "draft", "one", "memo", "line"];
    const POINTS: &[&str] = &["it", "that", "this", "them", "those", "these", "anything", "nothing", "everything"];
    let mut out: Vec<String> = text.split(' ').map(str::to_string).collect();
    let core = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let ends = |w: &str| w.ends_with([',', '.', ';', ':', '!', '?']) || w.contains('\n');
    let mut i = 0;
    while i < out.len() {
        let verb = core(&out[i]);
        i += 1;
        if !matches!(verb.as_str(), "fire" | "shoot" | "fling" | "whip") || ends(&out[i - 1]) { continue }
        let Some(end) = (i..out.len().min(i + 6)).take_while(|j| *j == i || !ends(&out[*j - 1])).find(|j| core(&out[*j]) == "off") else { continue };
        let between: Vec<String> = out[i..end].iter().map(|w| core(w)).collect();
        // What goes, named before "off" or behind it.
        let after: Vec<String> = if ends(&out[end]) { vec![] } else { out[end + 1..].iter().take(6).scan(false, |over, w| { let last = *over; *over |= ends(w); (!last).then(|| core(w)) })
            .take_while(|w| !matches!(w.as_str(), "and" | "then" | "but" | "to")).collect() };
        let thing = if between.is_empty() { &after } else { &between };
        let starts = thing.first().is_some_and(|w| has(POINTS, w) || has(NOT_VERBS, w) || has(SENT, w) || handle(w).is_some() || between.is_empty());
        let loose = thing.iter().any(|w| matches!(w.as_str(), "and" | "then" | "but" | "or" | "to" | "up")
            || matches!(w.as_str(), "turn" | "switch" | "shut" | "take" | "log" | "sign" | "cut" | "power" | "set" | "put"));
        let sent = thing.iter().any(|w| has(SENT, w) || handle(w).is_some()) || matches!(verb.as_str(), "fire" | "shoot") && thing.first().is_some_and(|w| has(POINTS, w));
        // "Don't fire anything off" rules it out whatever the thing is.
        let not = out[..i - 1].iter().rev().take(3).any(|w| matches!(core(w).replace('\u{2019}', "'").as_str(), "don't" | "dont" | "not" | "never" | "without"));
        if loose || !starts && !not || !sent && !not { continue }
        out[i - 1] = out[i - 1].to_lowercase().replace(&verb, "send");
        // What closed the clause stays: "fire it off, then …".
        let tail: String = out[end].chars().rev().take_while(|c| !c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
        out.remove(end);
        out[end - 1].push_str(&tail);
    }
    out.join(" ")
}

fn has(list: &[&str], word: &str) -> bool { list.contains(&word) }
/// Whether this word names something that is done.
pub(super) fn act(word: &str) -> bool { act_of(word).is_some() }

/// It names something that reaches somebody or can't be taken back.
pub(super) fn reaches(word: &str) -> bool { act_of(word).is_some_and(|a| !has(LOCAL, a) && !has(LOOKS, a)) }

/// Two names for the same act.
pub(super) fn alike(word: &str, key: &str) -> bool { act_of(word).is_some_and(|a| account(a) == key) }

fn act_word(word: &str) -> bool { has(VERBS, word) || has(NOUNISH, word) || has(PAYS, word) }

/// The act a word in another language names.
pub(super) fn foreign(word: &str) -> Option<&'static str> {
    if word.is_ascii() && word.len() < 3 { return None }
    // No spaces between words: 送信する holds 送信.
    let joined = word.chars().any(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}'));
    FOREIGN.iter().find(|(_, words)| words.split(' ').any(|w| w == word || joined && !w.is_ascii() && word.contains(w))).map(|(act, _)| *act)
}

/// The act a word in a control's name stands for, or `None` when it names none that is known.
fn act_of(word: &str) -> Option<&str> {
    if act_word(word) { return Some(word) }
    STEMS.iter().find(|(stem, _)| word.starts_with(stem)).map(|(_, act)| *act).or_else(|| foreign(word))
}

/// How a clause was joined to the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Join { Sentence, Comma, Colon, And, Then }

/// Single-quoted text becomes handles like the rest. Where a quote is left open, everything after it is text: `false`.
pub(super) fn unquote(text: &str, quoted: &[String]) -> (String, Vec<String>, bool) {
    let (mut out, mut names) = (String::new(), quoted.to_vec());
    let chars: Vec<char> = text.chars().collect();
    let (single, mut i) = (|c: char| matches!(c, '\'' | '‘' | '’' | '`' | '‚'), 0);
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '"' | '“' | '”' | '„' | '«' | '»' | '「' | '」') {
            // The double ones that closed were taken out already.
            return (out, names, false);
        }
        let starts = i == 0 || !chars[i - 1].is_alphanumeric();
        if single(c) && starts && chars.get(i + 1).is_some_and(|n| !n.is_whitespace()) {
            let end = (i + 2..chars.len()).find(|j| single(chars[*j]) && chars.get(j + 1).is_none_or(|n| !n.is_alphanumeric()));
            let Some(end) = end else { return (out, names, false) };
            names.push(chars[i + 1..end].iter().collect());
            out.push_str(&format!(" v{} ", names.len()));
            i = end + 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    (out, names, true)
}

/// Each sentence, and whether it ends as a question.
pub(super) fn sentences(text: &str) -> Vec<(String, bool)> {
    let (mut out, mut one) = (Vec::new(), String::new());
    let chars: Vec<char> = text.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        let ends = matches!(c, '\n' | ';' | '!' | '?' | '？' | '。' | '！') || *c == '.' && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if ends { out.push((std::mem::take(&mut one), matches!(c, '?' | '？'))) } else { one.push(*c) }
    }
    out.push((one, false));
    out.retain(|(s, _)| !s.trim().is_empty());
    out
}

/// A question asks to be told something, so nothing in it is an instruction, whichever clause it stands in. "Can you send
/// it?" is a request.
fn inquires(all: &[String], question: bool) -> bool {
    let start = all.iter().position(|w| !has(LEADS, w) || w == "you").unwrap_or(0);
    let (head, next) = (all.get(start).map_or("", String::as_str), all.get(start + 1).map_or("", String::as_str));
    if matches!(head, "can" | "could" | "would" | "will") && next == "you" { return all.get(start + 2).is_some_and(|w| matches!(w.as_str(), "tell" | "explain" | "see" | "have")) && question }
    if has(QUESTIONS, head) || matches!((head, next), ("do", "i" | "you" | "we" | "they" | "u")) { return true }
    // "Send it?" may only wonder. "Send it, ok?" doesn't.
    question && !all.last().is_some_and(|w| matches!(w.as_str(), "ok" | "okay" | "please" | "thanks" | "alright"))
}

/// It hangs on something ApexDriver can't settle by itself: "only if I approve", "unless he answered", "tonight".
fn depends(words: &[String]) -> bool {
    words.iter().enumerate().any(|(i, w)| {
        let rest = &words[i + 1..];
        match w.as_str() {
            // "If they have them", "if you can": what it finds while doing it.
            "if" if !rest.is_empty() && rest.iter().all(|w| matches!(w.as_str(), "possible" | "available" | "they" | "have" | "them" | "it" | "you" | "can" | "there" | "is"
                | "are" | "any" | "one" | "its" | "open" | "find" | "needed" | "necessary" | "still" | "in" | "stock")) => false,
            "if" | "unless" | "until" | "whenever" | "provided" | "assuming" | "supposing" | "except" | "pending" | "depending" => true,
            "when" | "once" => rest.is_empty() || !rest.iter().take_while(|w| *w != "and").all(|w| has(READY, w)),
            "after" | "before" | "while" => rest.first().is_some_and(|w| matches!(w.as_str(), "i" | "we" | "he" | "she" | "they" | "my" | "you" | "sam"))
                && !rest.iter().all(|w| has(READY, w)),
            "soon" => i > 0 && words[i - 1] == "as" && !rest.iter().all(|w| has(READY, w)),
            "later" | "tonight" | "tomorrow" | "eventually" | "sometime" => rest.is_empty(),
            _ => false,
        }
    })
}

/// "Send it at 5", "delete it in an hour": not now. "Delete the meeting on Monday" says which meeting.
fn waits(verb: &str, object: &[String]) -> bool {
    const DAYS: &[&str] = &["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "week", "month", "year", "morning", "afternoon", "evening", "weekend",
        "noon", "midnight", "tomorrow", "tonight", "lunch", "lunchtime", "dinner", "breakfast"];
    const MONTHS: &[&str] = &["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    const UNITS: &[&str] = &["hour", "hours", "minute", "minutes", "day", "days", "week", "weeks", "month", "months", "bit", "while", "moment"];
    let digit = |w: &String| w.starts_with(|c: char| c.is_ascii_digit());
    // "The schedule for Friday", "the invoice from January": which one, not when.
    let which = |at: usize| object[..at].iter().rev().find(|w| !has(DAYS, w) && !has(MONTHS, w) && !digit(w)
        && !matches!(w.as_str(), "the" | "a" | "next" | "this" | "last" | "coming" | "first" | "thing"))
        .is_some_and(|w| matches!(w.as_str(), "for" | "from" | "of" | "about" | "since" | "by" | "until" | "till" | "before" | "regarding"));
    let spoken = object.first().is_some_and(|w| matches!(w.as_str(), "it" | "this" | "that" | "them")) || has(SENDS, verb) && !matches!(verb, "reply" | "respond" | "answer")
        || matches!(verb, "call" | "phone" | "dial" | "ring" | "facetime" | "share");
    // "Tell Sam the meeting is Monday" says what to tell.
    let told = object.iter().any(|w| matches!(w.as_str(), "is" | "are" | "was" | "will" | "moved"));
    spoken && (object.windows(2).enumerate().any(|(i, w)| match w[0].as_str() {
        "at" => digit(&w[1]) || hour(&w[1]) || has(DAYS, &w[1]),
        "on" => has(DAYS, &w[1]) || has(MONTHS, &w[1]) || digit(&w[1]) || w[1] == "the" && object.get(i + 2).is_some_and(digit),
        "next" | "this" => has(DAYS, &w[1]) && !which(i),
        "in" => has(MONTHS, &w[1]) || object.iter().any(|w| has(UNITS, w)),
        "later" => w[1] == "today",
        "after" | "following" => w[1] != "that",
        // "March 3", "the 5th of March".
        m if has(MONTHS, m) => digit(&w[1]) && !which(i),
        n if n.starts_with(|c: char| c.is_ascii_digit()) => object[i + 1..].iter().find(|w| !matches!(w.as_str(), "of" | "from")).is_some_and(|w| has(MONTHS, w)) && !which(i),
        _ => false,
    }) || !told && object.last().is_some_and(|w| has(DAYS, w)) && !which(object.len() - 1))
}

/// An hour as a word: "at five".
pub(super) fn hour(word: &str) -> bool {
    matches!(word, "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine" | "ten" | "eleven" | "twelve" | "noon" | "midnight" | "half" | "quarter")
}

/// The words in pieces that each say one thing.
fn clauses(text: &str) -> Vec<(Join, Vec<String>)> {
    let mut pieces: Vec<(Join, String)> = vec![(Join::Sentence, String::new())];
    let chars: Vec<char> = text.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        let ends = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        let join = match c {
            '\n' | ';' | '!' | '?' => Some(Join::Sentence),
            '.' if ends => Some(Join::Sentence),
            ',' if ends => Some(Join::Comma),
            '(' | ')' | '—' | '–' => Some(Join::Comma),
            ':' if ends => Some(Join::Colon),
            _ => None,
        };
        match join {
            Some(join) => pieces.push((join, String::new())),
            None => if let Some(last) = pieces.last_mut() { last.1.push(*c) },
        }
    }
    let mut out: Vec<(Join, Vec<String>)> = Vec::new();
    for (join, piece) in pieces {
        let (mut join, mut words) = (join, Vec::new());
        let all = plain(&piece);
        for (i, word) in all.iter().enumerate() {
            // "I'm done with this so please delete it".
            let told = || all[i + 1..].iter().find(|w| !matches!(w.as_str(), "please" | "just")).is_some_and(|w| act_word(w) || has(PRESSES, w));
            let next = match word.as_str() {
                "and" | "also" | "plus" => Join::And,
                "then" | "but" => Join::Then,
                "so" | "please" if !words.is_empty() && told() => Join::Then,
                _ => { words.push(word.clone()); continue }
            };
            // ", and then": the stronger break counts.
            if words.is_empty() { if next == Join::Then || join == Join::Comma { join = next } } else {
                out.push((join, std::mem::take(&mut words)));
                join = next;
            }
        }
        if words.is_empty() { continue }
        out.push((join, words));
    }
    out
}

fn after_leads(mut words: &[String]) -> &[String] {
    'again: loop {
        for phrase in LEAD_PHRASES {
            if words.len() > phrase.len() && words.iter().zip(*phrase).all(|(a, b)| a == b) {
                words = &words[phrase.len()..];
                continue 'again;
            }
        }
        match words { [first, rest @ ..] if has(LEADS, first) && !rest.is_empty() => words = rest, _ => return words }
    }
}

fn money(word: &str) -> bool {
    matches!(word, "$" | "dollars" | "dollar" | "bucks" | "money" | "cash" | "euros" | "euro" | "pounds" | "usd" | "eur" | "gbp" | "payment")
}

pub(super) fn plural(word: &str) -> bool { word.len() >= 4 && word.ends_with('s') && !["ss", "us", "is", "ews"].iter().any(|e| word.ends_with(e)) }

impl Ask {
    fn new(verb: &str, rest: &[String]) -> Self {
        let object: Vec<String> = rest.iter().filter(|w| !has(EMPTY, w)).cloned().collect();
        // "Two drafts" and "12 files" count. "File 12" is one file, and "$20" is a sum.
        let number = rest.iter().enumerate().find_map(|(i, w)| {
            let money = i > 0 && rest[i - 1] == "$" || rest.get(i + 1).is_some_and(|n| money(n));
            NUMBERS.iter().find(|(name, _)| name == w).map(|(_, n)| *n).or_else(|| w.parse::<usize>().ok()
                .filter(|n| (2..=99).contains(n) && !money && (rest.get(i + 1).is_some_and(|n| n == "times") || rest[i + 1..].iter().any(|w| plural(w)))))
        });
        Self {
            verb: verb.to_string(), press: has(PRESSES, verb), opens: has(OPENS, verb), many: rest.iter().any(|w| has(QUANTITY, w)), number,
            plural: object.iter().any(|w| plural(w)) || matches!(rest.first().map(String::as_str), Some("them" | "those" | "these")),
            count: 1, text: false, who: Vec::new(), object,
            thing: rest.iter().take_while(|w| !has(PLACES, w)).filter(|w| !has(EMPTY, w)).cloned().collect(),
        }
    }

    /// Its object is the name of something on screen.
    pub(super) fn names(&self) -> bool { self.press || self.opens }

    /// Looking at something asks for nothing else: "review this draft" never sends it.
    fn covers(&self, act: &str) -> bool {
        if has(LOOKS, &self.verb) { return false }
        self.verb == act || COVERS.iter().any(|(asks, acts)| asks.split(' ').any(|a| a == self.verb) && acts.split(' ').any(|a| a == act))
    }

    fn pays(&self) -> bool { has(PAYS, &self.verb) || has(LEADS_TO_PAYING, &self.verb) }

    fn times(&self, act: &str) -> usize {
        if has(REPEATS, act) { return usize::MAX }
        if let Some(n) = self.number { return n.max(self.count) }
        if self.many || self.plural && has(BULK, act) { usize::MAX } else { self.count }
    }
}

/// Who an instruction to send something names: "to Sam", "text Sam", "send Sam the file".
fn recipient(verb: &str, object: &[String]) -> Vec<String> {
    let name = |w: &String| !has(EMPTY, w) && !has(NOT_VERBS, w) && !has(NEUTRAL, w) && !act_word(w) && handle(w).is_none() && !money(w)
        && !w.starts_with(|c: char| c.is_ascii_digit());
    let until = |words: &[String]| -> Vec<String> {
        words.iter().take_while(|w| !matches!(w.as_str(), "about" | "with" | "from" | "saying" | "on" | "in" | "via" | "using" | "at" | "for")).filter(|w| name(w)).cloned().collect()
    };
    let who = if let Some(to) = object.iter().rposition(|w| w == "to") { until(&object[to + 1..]) }
        else if matches!(verb, "tell" | "text" | "email" | "mail" | "message" | "dm" | "ping" | "ask" | "notify" | "remind" | "call" | "invite") {
            object.first().filter(|w| name(w)).into_iter().cloned().collect()
        } else if matches!(verb, "send" | "forward" | "shoot" | "drop") && object.len() > 1 && (has(NOT_VERBS, &object[1]) || handle(&object[1]).is_some()) {
            object.first().filter(|w| name(w)).into_iter().cloned().collect()
        } else { Vec::new() };
    if who.iter().any(|w| has(RELATIONS, w)) { Vec::new() } else { who }
}

pub(super) fn plain_reply(text: &str, quoted: &[String]) -> bool {
    quoted.is_empty() && text.chars().all(|c| c.is_alphabetic() || c.is_whitespace() || matches!(c, ',' | '.' | '!'))
}

impl Asks {
    /// `text`: the person's message with quoted text as handles (`v1`). `quoted`: that text, in order.
    pub(super) fn read(text: &str, quoted: &[String]) -> Self {
        let plain_reply = plain_reply(text, quoted);
        let (text, quoted, closed) = unquote(text, quoted);
        let mut asks = Self { said: plain(&text), plain_reply: plain_reply && closed, ..Default::default() };
        // After "read this line:" the rest of the message is the text it speaks of.
        let mut text = text.as_str();
        let mut cut = false;
        for (i, _) in text.match_indices(':').filter(|(i, _)| text[i + 1..].starts_with(char::is_whitespace)) {
            // Unless it announces what to do: "do this: …", "two things: …".
            let before = plain(&text[..i]);
            if !before.last().is_some_and(|w| matches!(w.as_str(), "this" | "things" | "following" | "steps" | "todo" | "tasks" | "please" | "ok" | "okay" | "next" | "favor" | "favour" | "alfred" | "you" | "now" | "today"))
                || before.iter().any(|w| has(LOOKS, w) || has(WORDINGS, w)) { (text, cut) = (&text[..i], true); break }
        }
        for (sentence, question) in sentences(text) {
            let kept = asks.list.len();
            let clear = asks.sentence(&sentence, &quoted) && !inquires(&plain(&sentence), question);
            // What isn't clearly an instruction asks for nothing: ApexDriver asks the person instead.
            if !clear { asks.list.truncate(kept) }
        }
        // "Email Sam: running late".
        if cut { if let Some(last) = asks.list.last_mut().filter(|a| a.covers("send")) { last.text = true } }
        // "Go for it" and the like name nothing, so they ask for nothing by themselves.
        asks
    }

    /// Reads one sentence. `false`: what it asks for hangs on something.
    fn sentence(&mut self, text: &str, quoted: &[String]) -> bool {
        let asks: &mut Self = self;
        let kept = asks.list.len();
        let mut clear = true;
        // The words of a message being dictated ("tell Sam I'm late and …"), and of a question about how to do something.
        let (mut body, mut how, mut listing, mut others) = (false, false, false, false);
        // It opened by telling something ("the page says click here and …"), and whether that is what somebody said.
        let (mut tells, mut reports) = (false, false);
        for (join, all) in clauses(text) {
            if matches!(join, Join::Sentence | Join::Then) { (body, how, listing, others) = (false, false, false, false) }
            let joined = |words: &[&str]| all.windows(words.len()).any(|w| w.iter().zip(words).all(|(a, b)| a == b));
            let first = |words: &[&str]| all.iter().any(|w| has(words, w));
            let doubt = all.first().is_some_and(|w| has(CONDITIONS, w));
            if joined(&["check", "with", "me"]) || joined(&["confirm", "with", "me"]) || joined(&["wait", "for", "me"])
                || joined(&["until", "i"]) || joined(&["after", "i"]) || joined(&["once", "i"]) || joined(&["before", "you"]) || joined(&["tell", "me", "before"])
                || (joined(&["ask", "me"]) || joined(&["show", "me"])) && (first(&["before"]) || all.last().is_some_and(|w| w == "first")) || joined(&["ask", "me"]) && !doubt
                || ["see", "check", "review", "approve", "look", "read"].iter().any(|w| joined(&["let", "me", w]))
                || ["say", "approve", "confirm"].iter().any(|w| joined(&["when", "i", w])) {
                asks.hold = true;
                asks.held.extend(all.iter().filter_map(|w| act_of(w)).filter(|w| !has(LOOKS, w)).map(str::to_string));
            }
            if first(&["only", "just"]) && first(&["draft", "type", "write", "compose", "prepare"]) && !first(&["send", "post", "submit"])
                || all.iter().any(|w| w == "draft") && all.iter().all(|w| has(EMPTY, w) || has(LEADS, w) || w == "draft") {
                asks.draft_only = true;
            }
            // "Leave it as a draft", "keep it in drafts", "save it as a draft instead".
            if first(&["draft", "drafts"]) && first(&["leave", "keep", "save", "stay"]) && !first(&["send", "post", "submit"]) { asks.draft_only = true }
            let words = after_leads(&all);
            if body && !matches!(words.first().map(String::as_str), Some("send" | "submit")) || how { continue }
            if reports || tells && join == Join::And { continue }
            // "Where people share and repost things" is about them; "what Sam sent and delete it" is not.
            if others && !matches!(words.get(1).map(String::as_str), Some("it" | "this" | "that" | "them" | "these" | "those")) { continue }
            others = all.iter().position(|w| matches!(w.as_str(), "where" | "who" | "which" | "that" | "what" | "how" | "when" | "why" | "whose"))
                .is_some_and(|i| all[i + 1..].iter().any(|w| act_word(w)));
            // "Messages that say send it and delete it".
            let quotes = others && all.iter().any(|w| has(REPORTS, w));
            // "The forward button is where?"
            if matches!(all.last().map(String::as_str), Some("where" | "why" | "what")) { continue }
            // "So I can review and send it": the person does that part.
            how = quotes || joined(&["so", "i"]) || joined(&["i", "can"]) || joined(&["i", "could"]);
            let Some(head) = words.first().map(String::as_str) else { continue };
            let list = |asks: &mut Self, words: &[String]| if let Some(last) = asks.list.last_mut().filter(|_| matches!(join, Join::And | Join::Comma)) {
                // "… to Sam and Alex": one more of the same.
                // One message may go to both. "Text Sam and Alex" is two, and so is "separately".
                let apart = asks.said.iter().any(|w| matches!(w.as_str(), "separately" | "individually" | "each"));
                if apart || !matches!(last.verb.as_str(), "send" | "email" | "mail" | "forward" | "share" | "invite" | "submit" | "post") { last.count += 1 }
                if !last.who.is_empty() { last.who.extend(words.iter().filter(|w| !has(EMPTY, w)).cloned()) }
                // "Text Sam and Alex that I'm late": the names, then what to write.
                let says = |w: &String| handle(w).is_some() || matches!(w.as_str(), "that" | "saying" | "im" | "ill" | "ive" | "i" | "we" | "to" | "if" | "its");
                let end = words.iter().position(says).unwrap_or(words.len());
                if end > 0 && end < words.len() && matches!(last.verb.as_str(), "tell" | "text" | "email" | "mail" | "message" | "dm" | "ping" | "ask" | "notify" | "remind") { last.text = true }
                let words = &words[..if last.text { end } else { words.len() }];
                last.object.extend(words.iter().filter(|w| !has(EMPTY, w)).cloned());
            };
            // "When it's done, send it" is an instruction. "If Sam agrees, send it" is one only the person can settle.
            if has(CONDITIONS, head) && !matches!(head, "since" | "because") && depends(words) { clear = false }
            let known = act_word(head) || has(PRESSES, head) || has(OPENS, head) || has(LOOKS, head) || has(PLACES, head) || has(CONDITIONS, head)
                || COVERS.iter().any(|(asks, _)| asks.split(' ').any(|a| a == head)) || has(DOES, head);
            if !known && depends(words) { clear = false }
            if asks.list.len() == kept && !known {
                tells = true;
                reports |= words.iter().any(|w| has(REPORTS, w));
            }
            if has(QUESTIONS, head) || has(CONDITIONS, head) || matches!((head, words.get(1).map(String::as_str)),
                ("do", Some("i" | "you" | "we" | "they" | "u"))) {
                how = words.iter().any(|w| w == "how");
                listing = true;
                continue;
            }
            if has(NOT_VERBS, head) { list(asks, words); continue }
            let mut at = 0;
            if has(PLACES, head) {
                // "In Mail send Sam the file".
                let Some(i) = (1..words.len()).find(|i| act_word(&words[*i]) && !has(NOT_VERBS, &words[i - 1])
                    && (has(VERBS, &words[*i]) || words.get(i + 1).is_some_and(|n| has(OBJECTS, n)))) else { continue };
                at = i;
            } else if matches!(head, "use" | "open" | "launch" | "go") {
                // "Use Mail to send Sam the file", never "open the link to delete your account".
                if let Some(i) = (1..words.len().min(6)).find(|i| words[*i] == "to" && words.get(i + 1).is_some_and(|w| has(VERBS, w))) {
                    if !words[1..i].iter().any(|w| matches!(w.as_str(), "link" | "page" | "button" | "email" | "message" | "article" | "post" | "site" | "website" | "form")) { at = i + 1 }
                }
            }
            let (verb, rest) = (words[at].as_str(), &words[at + 1..]);
            if at == 0 && matches!((verb, rest.first().map(String::as_str)), ("tell" | "show" | "remind" | "let" | "ask" | "give", Some("me" | "us"))) || has(LOOKS, verb) || verb == "pull" && rest.first().is_some_and(|w| w == "up") {
                how |= rest.windows(2).any(|w| w[0] == "how" && matches!(w[1].as_str(), "to" | "do" | "i" | "you"));
                listing = !matches!(verb, "find" | "look" | "check" | "search");
                if !matches!(rest.first().map(String::as_str), Some("me" | "us")) || verb == "show" { asks.list.push(Ask::new(verb, rest)) }
                continue;
            }
            if matches!(join, Join::And | Join::Comma) && has(NOUNISH, verb) && !has(VERBS, verb) {
                let next = rest.first().map(String::as_str);
                let quote = next.is_some_and(|w| handle(w).is_some());
                let after_it = asks.list.last().is_some_and(|a| a.object.is_empty());
                let alone = next.is_none() && (after_it || !listing && has(BARE_OK, verb));
                // "… and email Sam the receipt".
                let tells = !listing && matches!(verb, "email" | "text" | "message" | "call" | "dm" | "ping" | "mail") && next.is_some_and(|w| !act_word(w) && !has(NEUTRAL, w))
                    && rest.get(1).is_some_and(|w| has(NOT_VERBS, w) || handle(w).is_some() || matches!(w.as_str(), "about" | "saying"));
                if !(alone || quote || tells || next.is_some_and(|w| has(OBJECTS, w)) || next.is_some() && !listing && !NOUNISH.contains(&next.unwrap_or("")) && after_it) {
                    list(asks, words);
                    continue;
                }
            }
            // "What is the default browser, Safari?"
            if listing && !matches!(join, Join::Sentence | Join::Then) && !act_word(verb) && !has(PRESSES, verb) { continue }
            if !act_word(verb) && !has(PRESSES, verb) && !has(OPENS, verb) && !COVERS.iter().any(|(asks, _)| asks.split(' ').any(|a| a == verb)) { list(asks, words) }
            let mut rest: Vec<String> = rest.to_vec();
            let mut verb = verb.to_string();
            // "Let Sam know …".
            if verb == "let" { if rest.iter().any(|w| w == "know") { verb = "tell".into() } else { continue } }
            // "Start deleting the old ones".
            if matches!(verb.as_str(), "start" | "begin" | "keep" | "mind") || rest.iter().any(|w| w == "by") {
                // "Clean up by deleting the old ones".
                let at = rest.iter().position(|w| w == "by").map_or(0, |i| i + 1);
                let shorter = |w: &str| { let mut chars = w.chars(); chars.next_back(); chars.as_str().to_string() };
                if let Some(act) = rest.get(at).and_then(|w| w.strip_suffix("ing")).and_then(|w| [w.to_string(), format!("{w}e"), shorter(w)]
                    .into_iter().find(|w| act_word(w))) { verb = act; rest.drain(..=at); }
            }
            // "Turn down the invite", "say yes to Sam's request".
            let second = rest.first().cloned().unwrap_or_default();
            let third = rest.get(1).is_some_and(|w| w == "to");
            if let Some(act) = match (verb.as_str(), second.as_str()) {
                ("turn", "down") if !rest.iter().any(|w| matches!(w.as_str(), "volume" | "sound" | "music" | "brightness" | "it")) => Some("decline"),
                ("kick", "off") => Some("start"),
                ("say", "no") if third => Some("decline"),
                ("say", "yes") if third => Some("accept"),
                ("format", _) if rest.iter().any(|w| matches!(w.as_str(), "disk" | "drive" | "usb" | "card")) => Some("erase"),
                _ => None,
            } {
                if act != "erase" { rest.remove(0); }
                verb = act.into();
            }
            // "Click on the post from Anna": the post is a thing here, not the act.
            if has(PRESSES, &verb) {
                let menu = rest.iter().any(|w| matches!(w.as_str(), "menu" | "list" | "toolbar" | "dropdown" | "popup" | "options"));
                rest = rest.iter().enumerate().filter(|(i, w)| !(has(NOUNISH, w) && !menu && rest.get(i + 1).is_some_and(|n|
                    matches!(n.as_str(), "from" | "by" | "that" | "of" | "about" | "where" | "with")))).map(|(_, w)| w.clone()).collect();
            }
            const TALKS: &[&str] = &["tell", "ask", "text", "message", "email", "mail", "remind", "notify", "say", "dm", "ping", "reply", "respond",
                "write", "type", "post", "comment", "tweet", "draft", "answer", "note"];
            // "Move it to the Trash".
            if matches!(verb.as_str(), "move" | "put" | "drag") && rest.iter().any(|w| w == "trash") {
                verb = "trash".into();
                rest.retain(|w| w != "trash");
            }
            let mut told = rest.len();
            // "Choose Archive from the menu", "click Send on Sam's email": what stands after is where it is.
            if has(PRESSES, &verb) {
                if let Some(at) = (1..rest.len()).find(|i| matches!(rest[*i].as_str(), "from" | "on" | "in" | "at" | "for" | "under" | "beside" | "near" | "next" | "below" | "above")) {
                    if rest[..at].iter().any(|w| act(w)) { rest.truncate(at); told = at }
                }
            }
            let talks = has(TALKS, &verb) || matches!(verb.as_str(), "send" | "shoot" | "drop" | "leave" | "give" | "fire" | "make")
                && rest.iter().take_while(|w| *w != "saying" && *w != "that").any(|w| matches!(w.as_str(), "text" | "message" | "email" | "note" | "dm" | "reply" | "comment" | "line"));
            if talks {
                let starts = rest.iter().enumerate().position(|(i, w)| matches!(w.as_str(), "that" | "saying" | "say" | "if" | "whether" | "im" | "ill" | "ive" | "i"
                    | "we" | "he" | "she" | "they" | "its" | "youre" | "you" | "your" | "not" | "how" | "why" | "what" | "when" | "where")
                    && !(i == 0 && w == "that") || i > 0 && w == "to" && matches!(verb.as_str(), "tell" | "ask" | "remind"));
                if let Some(i) = starts { body = true; told = i }
            }
            let (object, message) = rest.split_at(told);
            // "Snooze it until tomorrow" says when. "Send it tomorrow" says not now.
            if depends(object) && !matches!(verb.as_str(), "schedule" | "reschedule" | "book" | "reserve" | "snooze" | "create" | "make" | "add" | "invite" | "move" | "postpone" | "set") { clear = false }
            if waits(&verb, object) { clear = false }
            let mut ask = Ask::new(&verb, object);
            let goes = has(TALKS, &verb) || matches!(verb.as_str(), "send" | "submit" | "publish" | "share" | "deliver");
            ask.text = goes && (!message.is_empty() || object.iter().any(|w| handle(w).is_some()));
            ask.who = recipient(&verb, object);
            // A control may be named by a quote ("click “Archive”"); any other quote is only text.
            if ask.press || ask.opens {
                ask.object = ask.object.iter().flat_map(|w| handle(w).and_then(|i| quoted.get(i)).map_or_else(|| vec![w.clone()], |q| plain(q))).collect();
            } else { ask.object.retain(|w| handle(w).is_none()) }
            // "Send Sam 20 dollars" pays.
            if matches!(verb.as_str(), "send" | "give" | "wire" | "transfer" | "lend" | "make" | "move" | "shoot") && object.iter().chain(message).any(|w| money(w)) {
                // It asks for the payment and not for a message.
                asks.list.push(Ask { verb: "pay".into(), number: None, ..ask });
                continue;
            }
            // "Leave a comment", "place the order": the noun is the act.
            let any = matches!(verb.as_str(), "place" | "submit" | "complete" | "finish" | "start" | "stop" | "begin" | "confirm" | "end");
            if any || matches!(verb.as_str(), "make" | "leave" | "give" | "do" | "drop" | "shoot" | "fire" | "add" | "put" | "get" | "have") {
                if let Some(noun) = object.iter().take(4).enumerate().find(|(i, w)| act_word(w)
                    && object.get(i.wrapping_sub(1)).is_some_and(|d| matches!(d.as_str(), "a" | "an") || any)
                    // "A comment field" is a field.
                    && object.get(i + 1).is_none_or(|n| has(EMPTY, n) || has(NEUTRAL, n) || handle(n).is_some()
                        || matches!(n.as_str(), "to" | "for" | "on" | "with" | "about" | "from" | "at" | "in" | "under" | "of"))).map(|(_, w)| if w == "review" { "rate".to_string() } else { w.clone() }) {
                    let rest: Vec<String> = object.iter().filter(|w| **w != noun).cloned().collect();
                    asks.list.push(Ask::new(&noun, &rest));
                }
            }
            // "Drop Anna a note", "shoot Sam a message".
            if talks && matches!(verb.as_str(), "shoot" | "drop" | "fire") { asks.list.push(Ask { verb: "send".into(), ..ask.clone() }) }
            asks.list.push(ask);
        }
        clear
    }

    /// The person said yes to a question ApexDriver showed them. The act it offers is then asked for, once. The planner
    /// wrote the question, so only what stands in the offer itself counts: never a word it speaks about.
    pub(super) fn agreed(&mut self, masked: &str, quoted: &[String]) {
        const OFFERS: &[&[&str]] = &[&["should", "i"], &["shall", "i"], &["do", "you", "want", "me", "to"], &["want", "me", "to"],
            &["would", "you", "like", "me", "to"], &["ok", "to"], &["okay", "to"], &["is", "it", "ok", "to"], &["can", "i"], &["may", "i"], &["ready", "to"]];
        let (text, quoted, _) = unquote(masked, quoted);
        let Some((last, _)) = sentences(&text).pop() else { return };
        let words = plain(&last);
        if words.iter().any(|w| w == "or") || depends(&words) { return }
        // "Should I delete it?" or just "Delete it?".
        let offer = OFFERS.iter().find(|o| words.len() > o.len() && words.iter().zip(**o).all(|(a, b)| a == b)).map(|o| o.len())
            .or_else(|| words.first().is_some_and(|w| act_word(w) || has(PRESSES, w)).then_some(0));
        let Some(offer) = offer else { return };
        let mut asked = Self::default();
        let words = &words[offer..];
        if !asked.sentence(&words.join(" "), &quoted) { return }
        // "Search for the words Save and Send": the second is one of the words.
        let speaks = words.iter().any(|w| has(WORDINGS, w)) || words.first().is_some_and(|w| has(LOOKS, w));
        let first = asked.list.first().cloned();
        asked.list.retain(|a| Some(a) == first.as_ref() || !speaks && (!a.object.is_empty() || words.iter().any(|w| matches!(w.as_str(), "it" | "them" | "this"))));
        self.said.extend(words.iter().cloned());
        self.list.extend(asked.list.into_iter().map(|a| Ask { many: false, plural: false, count: 1, ..a }));
    }

    /// The reply is a plain yes.
    pub(super) fn agrees(&self) -> bool {
        let words: Vec<&str> = self.said.iter().map(String::as_str).collect();
        // A prefix cannot authorize the rest of the sentence ("ok skip it").
        self.plain_reply && matches!(words.as_slice(),
            ["yes" | "yeah" | "yep" | "yup" | "sure" | "ok" | "okay" | "absolutely" | "definitely" | "correct" | "right"]
            | ["yes" | "ok" | "okay" | "sure", "please"]
            | ["go", "ahead"] | ["do", "it"] | ["please", "do"] | ["go", "for", "it"] | ["sounds", "good"]
            | ["yes", "go", "ahead"] | ["yes", "please", "do"])
    }

    /// They want to be asked before this. `out`: it reaches someone or can't be taken back.
    pub(super) fn holds(&self, name: &Name, out: bool) -> bool { self.hold && (out || name.acts.iter().any(|a| self.held.contains(a))) }

    /// "Close it without saving".
    pub(super) fn drops(&self) -> bool { self.said.windows(2).any(|w| w[0] == "without" && w[1] == "saving") && self.tells(&["close", "quit", "exit"]) }

    /// Newer words that put something else in the place of what was asked: "actually, just archive it", "no, the other one".
    pub(super) fn corrects(&self) -> bool {
        self.draft_only || self.said.iter().take(3).any(|w| matches!(w.as_str(), "wait" | "scratch" | "stop" | "nevermind" | "hold")) || self.said.windows(2).any(|w| w[0] == "never" && w[1] == "mind")
            || !self.list.is_empty() && (self.said.iter().take(3).any(|w| matches!(w.as_str(), "actually" | "no" | "nope" | "sorry"))
                || self.said.iter().any(|w| matches!(w.as_str(), "instead" | "rather")))
    }

    /// The reply to a question asks for something else in place of what was going on: "actually, show my calendar instead".
    /// "Use the new one instead" and "no, the other one" only answer it.
    pub(super) fn replaces(&self) -> bool {
        let starts = |words: &[&str]| self.said.iter().take(3).any(|w| has(words, w));
        let does = |a: &Ask| act_word(&a.verb) && !has(LOCAL, &a.verb);
        let looks = |a: &Ask| (has(LOOKS, &a.verb) || has(OPENS, &a.verb)) && a.verb != "use" && !a.object.is_empty();
        if starts(&["scratch", "stop", "nevermind"]) || self.said.windows(2).any(|w| w[0] == "never" && w[1] == "mind") { return true }
        if starts(&["actually", "wait", "hold"]) || self.said.iter().any(|w| matches!(w.as_str(), "instead" | "rather")) { return self.list.iter().any(|a| does(a) || looks(a)) }
        starts(&["no", "nope", "sorry"]) && self.list.iter().any(does)
    }

    fn says(&self, word: &str) -> bool { self.said.iter().any(|w| w == word) || self.list.iter().any(|a| a.object.iter().any(|w| w == word)) }

    /// The person told ApexDriver to do one of these.
    pub(super) fn tells(&self, verbs: &[&str]) -> bool { self.list.iter().any(|a| has(verbs, &a.verb)) }

    /// The person asked for something this act is part of.
    pub(super) fn covers(&self, act: &str) -> bool { self.list.iter().any(|a| a.covers(act)) }

    /// Only "no".
    pub(super) fn bare_no(&self) -> bool { self.said.iter().all(|w| matches!(w.as_str(), "no" | "nope" | "nah" | "not" | "really" | "thanks" | "dont" | "bother" | "thats" | "ok" | "fine")) }

    /// Nothing is asked for or named: "no, leave it".
    pub(super) fn retracts(&self) -> bool {
        const NO: &[&str] = &["no", "nope", "nah", "not", "dont", "never", "mind", "nevermind", "leave", "keep", "stop", "wait", "cancel", "hold",
            "nothing", "none", "neither", "alone", "yet", "later", "thanks", "forget", "way"];
        self.said.iter().any(|w| has(NO, w) && !matches!(w.as_str(), "thanks" | "way" | "later" | "yet")) && self.said.iter().all(|w| has(NO, w) || has(EMPTY, w) || has(LEADS, w))
    }

    /// The name on a button that starts an answer, which the person mentioned ("draft a reply").
    pub(super) fn mentions(&self, name: &Name) -> bool {
        name.acts.iter().any(|a| self.covers(a) || self.list.iter().any(|ask| matches!(ask.verb.as_str(), "write" | "draft" | "compose" | "prepare" | "type" | "start")
            && ask.object.iter().any(|w| w == a || matches!((w.as_str(), a.as_str()), ("response" | "answer", "reply")))))
    }

    /// They asked for something that ends with Done or OK.
    pub(super) fn settles(&self) -> bool { self.tells(SETTLES) }

    pub(super) fn only_looks(&self) -> bool {
        !self.list.is_empty() && self.list.iter().all(|a| has(LOOKS, &a.verb))
    }

    /// A shopping goal followed by a request to see alternatives leaves
    /// the choice with the person.
    pub(super) fn comparing(&self) -> bool {
        self.list.last().is_some_and(|a| has(LOOKS, &a.verb) && (a.verb == "compare"
            || a.object.iter().any(|w| matches!(w.as_str(), "options" | "alternatives" | "choices" | "prices"))))
    }

    /// They want the text of the box with this name changed: "change the title to Budget", in the box "Title".
    pub(super) fn edits(&self, label: &str) -> bool {
        let label = plain(label);
        self.list.iter().filter(|a| !a.press && !a.opens).any(|a| a.object.iter().any(|w| label.contains(w)))
    }

    /// They named one field, so another isn't what they meant.
    pub(super) fn names_a_field(&self) -> bool {
        const FIELDS: &[&str] = &["title", "name", "subject", "address", "date", "time", "phone", "amount", "price", "description", "caption", "heading", "headline",
            "city", "zip", "postcode", "url", "username", "bio", "label", "field", "recipient", "quantity"];
        self.list.iter().filter(|a| !a.press && !a.opens).any(|a| a.object.iter().take(3).any(|w| has(FIELDS, w)))
    }

    pub(super) fn sends(&self) -> bool { !self.draft_only && SENDS.iter().any(|s| self.covers(s)) }

    /// The person's instruction for a control with this name, or `None` when they gave none.
    pub(super) fn asked(&self, label: &str, kind: Kind) -> Option<Grant> {
        let name = Name::read(label);
        if name.words.is_empty() && !name.pays { return None }
        if name.drops() { return self.drops().then(|| Grant { key: "discard".into(), pays: false, times: 1, text: false, who: Vec::new() }) }
        // More than the person said it could reach.
        if name.words.iter().chain(&name.objects).any(|w| MUST_SAY.iter().any(|set| has(set, w) && !set.iter().any(|s| self.says(s)))) { return None }
        if name.pays {
            // Named, or on the way to what they asked for. Either way the card comes first.
            let named = |a: &Ask| a.press && name.acts.iter().chain(&name.words).any(|w| a.object.contains(w));
            let ordered = |a: &Ask| a.object.iter().any(|w| has(PAYS, w)) && matches!(a.verb.as_str(), "start" | "begin" | "make" | "place" | "complete" | "finish" | "confirm" | "try" | "signup")
                || a.verb == "get" && a.object.first().is_some_and(|w| has(PAYS, w) || w == "subscription");
            return self.list.iter().any(|a| a.pays() || named(a) || ordered(a)).then(|| Grant { key: "pay".into(), pays: true, times: 1, text: false, who: Vec::new() });
        }
        if name.acts.is_empty() {
            // No act anyone here knows. Only its very name, in an instruction, asks for it.
            let ask = self.list.iter().find(|a| {
                let mine = |w: &String| a.object.contains(w) || a.verb == *w;
                (a.press || a.verb == name.words[0]) && name.words.iter().any(mine) && name.words.iter().all(|w| mine(w) || has(NEUTRAL, w) || has(EMPTY, w))
            })?;
            return Some(Grant { key: name.words.join(" "), pays: false, times: ask.times(""), text: false, who: Vec::new() });
        }
        let mut grant: Option<Grant> = None;
        for act in &name.acts {
            let ask = self.list.iter().filter(|a| a.covers(act) || a.press && a.object.iter().any(|w| w == act || act_of(w) == Some(act))
                || matches!(a.verb.as_str(), "open" | "go" | "show" | "switch") && a.object.iter().any(|w| w == act)
                    && match kind { Kind::Control => false, Kind::Menu => has(NOUNISH, act), Kind::Place => act == "trash" })
                .filter(|a| a.press || self.about(a, act, &name)).max_by_key(|a| a.times(act))?;
            if self.draft_only && has(SENDS, act) && !ask.press { return None }
            let key = account(act);
            let here = Grant { key: key.into(), pays: false, times: ask.times(act), text: ask.text, who: ask.who.clone() };
            // The act that reaches furthest is the one counted.
            if grant.as_ref().is_none_or(|g| has(LOCAL, &g.key) && !has(LOCAL, key)) { grant = Some(here) }
        }
        grant
    }

    /// What the person called the thing to take away: "the Budget file" is budget. Words that any item has, or that only
    /// say which in time, tell nothing.
    pub(super) fn named_for(&self, act: &str) -> Vec<String> {
        let named = |of: fn(&Ask) -> &Vec<String>| self.list.iter().filter(|a| a.covers(act) && !a.press).flat_map(|a| of(a).iter()).filter(|w| Self::name(w)).cloned().collect::<Vec<_>>();
        let things = if self.takes_several(act) { vec![] } else { named(|a| &a.thing) };
        if things.is_empty() { named(|a| &a.object) } else { things }
    }

    /// Numbers in what they called it: "Report 2". Not how many there are.
    pub(super) fn numbers_for(&self, act: &str) -> Vec<String> {
        self.list.iter().filter(|a| a.covers(act) && !a.press).flat_map(|a| a.object.iter().filter(|w| w.bytes().all(|b| b.is_ascii_digit()) && w.parse().ok() != a.number)).cloned().collect()
    }

    /// They asked for this to be done to more than one thing.
    pub(super) fn takes_several(&self, act: &str) -> bool {
        self.list.iter().filter(|a| a.covers(act)).any(|a| a.many || a.plural || a.count > 1 || a.number.is_some_and(|n| n > 1))
    }

    /// The word says which thing it is, as far as anyone can compare it with a list. "Spam" and "yesterday" describe one.
    fn name(w: &str) -> bool {
        // Acts that are as often what a file is called.
        const CALLED: &[&str] = &["report", "review", "quote", "book", "release", "schedule", "record", "update", "trade", "bid", "call", "vote"];
        const WHEN: &[&str] = &["old", "older", "oldest", "new", "newer", "newest", "last", "latest", "recent", "first", "second", "third", "next", "previous", "other", "whole", "entire", "current", "empty",
            "spam", "junk", "duplicate", "duplicates", "unused", "unread", "blank", "broken", "wrong", "extra", "big", "biggest", "large", "largest", "small", "smallest", "yesterday", "tomorrow",
            "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "week", "month", "year", "morning", "afternoon", "evening"];
        !has(NEUTRAL, w) && !w.strip_suffix('s').is_some_and(|w| has(NEUTRAL, w)) && !has(EMPTY, w) && !has(SOFT, w)
            && !has(QUANTITY, w) && !has(WHEN, w) && !has(PLACES, w) && (!act_word(w) || has(CALLED, w)) && !KINDS.iter().any(|k| has(k, w)) && !w.bytes().all(|b| b.is_ascii_digit())
            && !NUMBERS.iter().any(|(n, _)| *n == w)
    }

    /// The control is about what the person named, as far as its own name says.
    fn about(&self, ask: &Ask, act: &str, name: &Name) -> bool {
        let one = |w: &str| w.strip_suffix("es").filter(|w| w.len() > 2).or_else(|| w.strip_suffix('s')).unwrap_or(w).to_string();
        let same = |a: &str, b: &str| a == b || a.len() > 3 && b.len() > 3 && (one(a) == b || one(b) == a)
            || MUST_SAY.iter().chain(KINDS).any(|set| has(set, a) && has(set, b));
        // An act's noun is something else to act on ("Create post" when they said a note).
        let stranger = |w: &String| has(NOUNISH, w) && !has(NEUTRAL, w) && !has(LOCAL, w) && !self.said.iter().any(|s| same(s, w)) && !ask.covers(w);
        if name.objects.iter().any(stranger) { return false }
        if has(DESTROYS, act) {
            let kind = |w: &String| KINDS.iter().position(|k| has(k, w));
            let mine: Vec<usize> = ask.object.iter().filter_map(kind).collect();
            if !mine.is_empty() && name.objects.iter().filter_map(kind).any(|k| !mine.contains(&k)) { return false }
        }
        if has(LOCAL, act) { return true }
        // "Send file to Alex" is not "send the file to Sam": who it goes to and what it is each have to be the person's. A
        // word any file or message has ("file") says nothing about which.
        let tells = |w: &&String| !has(NEUTRAL, w) && !has(EMPTY, w) && !has(SOFT, w) && !matches!(w.as_str(), "other" | "others" | "people" | "along")
            && !w.bytes().all(|b| b.is_ascii_digit());
        let meant = |words: &[&String]| words.iter().any(|w| self.said.iter().chain(&ask.object).any(|s| same(s, w)));
        let to: Vec<&String> = name.to.iter().filter(tells).collect();
        if !to.is_empty() && !meant(&to) { return false }
        let which: Vec<&String> = name.objects.iter().filter(|w| !name.to.contains(w)).filter(tells).collect();
        // With nothing named ("delete it") there is nothing to compare: it is what they are looking at.
        which.is_empty() || meant(&which) || !ask.object.iter().any(|w| tells(&w) && !act_word(w))
    }
}

/// Acts that come to the same are counted as one: deleting a thing and moving it to the trash take away two things.
fn account(act: &str) -> &str {
    const ONE: &[&[&str]] = &[&["delete", "trash", "remove", "erase", "discard", "clear", "empty", "wipe", "purge", "destroy"], &["accept", "approve", "agree", "allow", "rsvp", "attend"],
        &["decline", "reject", "deny"], &["call", "phone", "dial", "facetime", "audio", "ring"], &["hangup", "end", "leave", "exit"],
        &["like", "heart", "love", "upvote", "favorite", "react"], &["signup", "register", "enroll", "join"], &["repost", "retweet", "boost"]];
    if has(SENDS, act) && !matches!(act, "repost" | "retweet") { return "send" }
    ONE.iter().find(|same| has(same, act)).map_or(act, |same| same[0])
}

/// The number of the quote a word stands for.
fn handle(word: &str) -> Option<usize> {
    word.strip_prefix('v').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<usize>().ok()).and_then(|n| n.checked_sub(1))
}

/// A control's name, read for what it does.
pub(super) struct Name {
    words: Vec<String>,
    /// What it does, most often one thing. "Save and send" does two.
    acts: Vec<String>,
    /// What it does it to.
    objects: Vec<String>,
    /// Those of them it goes to ("Send file to Alex").
    to: Vec<String>,
    pub pays: bool,
    /// "OK", "Continue": it finishes something and doesn't say what.
    pub soft: bool,
    /// "Don't send", "Not now".
    pub declines: bool,
    /// "Order history": a list to look at.
    pub list: bool,
}

impl Name {
    pub(super) fn read(label: &str) -> Self {
        let all = plain(label);
        let words: Vec<String> = all.iter().filter(|w| *w != "$" && !w.bytes().all(|b| b.is_ascii_digit())).cloned().collect();
        let declines = matches!(words.first().map(String::as_str), Some("dont")) && !words.iter().any(|w| matches!(w.as_str(), "save" | "keep" | "cancel"))
            || matches!(words.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), ["not", "now"] | ["no"] | ["no", "thanks"] | ["maybe", "later"] | ["cancel"] | ["dismiss"]);
        let (mut acts, mut objects): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let (mut verbs, mut goes, mut to) = (true, false, Vec::new());
        // "Konto löschen" and "Eliminar cuenta" say what they do it to, as "Delete account" does.
        let abroad = words.iter().any(|w| foreign(w).is_some());
        for (i, w) in words.iter().enumerate() {
            if let Some(noun) = super::abroad::noun(w).filter(|_| abroad && foreign(w).is_none()) {
                objects.extend(noun.split(' ').filter(|n| !has(EMPTY, n)).map(str::to_string));
                continue;
            }
            let led = i > 0 && matches!(words[i - 1].as_str(), "and" | "to" | "then" | "please" | "or");
            match act_of(w) {
                Some(act) if !has(SOFT, act) && (verbs || led || !has(NOUNISH, act) || foreign(w).is_some()) => { acts.push(act.to_string()); verbs = false }
                // "Continue to payment", "Place your order".
                _ if led && w == "payment" => { acts.push("pay".into()); verbs = false }
                _ if has(SOFT, w) || has(EMPTY, w) || has(&["place", "make", "leave", "quick"], w) => {}
                _ => {
                    goes |= i > 0 && !acts.is_empty() && (matches!(words[i - 1].as_str(), "to" | "for") || words[i - 1] == "with" && words[i.saturating_sub(2)] != "along");
                    if goes { to.push(w.clone()) }
                    objects.push(w.clone());
                    verbs = false;
                }
            }
        }
        // "Save", "Finish" and "Apply" say what they do when nothing stronger stands beside them.
        if acts.is_empty() && !declines { acts.extend(words.iter().filter(|w| matches!(w.as_str(), "save" | "apply" | "finish" | "complete")).take(1).cloned()) }
        if !declines && buys_abroad(label, &words) { acts.insert(0, "buy".into()) }
        // "Order history" and "Orders by date" are lists.
        let list = acts.first().is_some_and(|a| a == "order") && objects.iter().any(|w| matches!(w.as_str(), "history" | "details" | "status" | "number" | "summary" | "tracking"));
        if list { acts.clear() }
        let priced = all.windows(2).any(|w| w[0] == "$" && w[1].starts_with(|c: char| c.is_ascii_digit()) || w[1] == "$" && w[0].ends_with(|c: char| c.is_ascii_digit()));
        let pays = !declines && !list && (acts.iter().any(|a| has(PAYS, a)) || words.iter().any(|w| w == "trial") && !acts.is_empty() || priced && words.len() <= 4);
        let soft = acts.is_empty() && !words.is_empty() && words.iter().any(|w| has(SOFT, w) || matches!(foreign(w), Some("confirm" | "continue")))
            || acts.iter().all(|a| a == "confirm" || has(SOFT, a)) && !acts.is_empty();
        Self { words, acts, objects, to, pays, soft, declines, list }
    }

    /// "Book now", "Reserve".
    pub(super) fn books(&self) -> bool { self.acts.iter().any(|a| has(LEADS_TO_PAYING, a)) }

    /// "Submit", "Join", "Accept": it may be what commits to a price.
    pub(super) fn commits(&self) -> bool {
        self.acts.iter().any(|a| matches!(a.as_str(), "submit" | "join" | "signup" | "register" | "enroll" | "apply" | "accept" | "agree"))
    }

    /// A price on an unrelated page cannot reclassify an independent act
    /// (for example Delete or Send) as a way of completing a purchase.
    pub(super) fn independent_action(&self) -> bool {
        self.acts.iter().any(|a| has(DESTROYS, a) && a != "cancel"
            || has(SENDS, a) && a != "submit" || matches!(a.as_str(), "wipe" | "purge" | "destroy"))
    }

    /// "Delete" or "Delete message", and nothing about which.
    pub(super) fn bare(&self) -> bool { self.objects.iter().all(|w| has(NEUTRAL, w) || KINDS.iter().any(|k| has(k, w))) }

    /// Nothing here says what it does: no act, nothing soft, and not a way out.
    pub(super) fn unknown(&self) -> bool { self.acts.is_empty() && !self.soft && !self.declines && !self.list && !self.words.is_empty() }

    /// "Don't Save" throws the text away.
    pub(super) fn drops(&self) -> bool { self.words.iter().map(String::as_str).eq(["dont", "save"]) }

    pub(super) fn sends(&self) -> bool { self.acts.iter().any(|a| has(SENDS, a)) }

    /// The person ruled this out under another name for it: "don't delete it" covers Trash and Remove too.
    pub(super) fn same_loss(&self, stem: &str, asks: &Asks) -> bool {
        const LOSSES: &[&str] = &["delete", "trash", "remove", "erase", "discard", "wipe", "purge", "destroy"];
        act_of(stem).or_else(|| LOSSES.iter().find(|w| w.starts_with(stem)).copied()).is_some_and(|w| has(LOSSES, w))
            && self.acts.iter().any(|a| has(LOSSES, a) && !asks.tells(&[a]))
    }

    /// It does something that is known to reach someone, or can't be taken back.
    pub(super) fn acts_out(&self) -> bool { !self.declines && self.acts.iter().any(|a| !has(LOCAL, a)) }

    /// Its name is hardly ever anything but an act.
    pub(super) fn commands(&self) -> bool { !self.declines && self.acts.iter().any(|a| has(VERBS, a)) }

    /// It opens or finishes a message, depending on whether there is a message yet.
    pub(super) fn answers(&self) -> bool { self.acts.len() == 1 && matches!(self.acts[0].as_str(), "reply" | "respond" | "comment" | "message" | "email" | "forward") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str, label: &str) -> Option<Grant> { Asks::read(text, &[]).asked(label, Kind::Control) }

    #[test]
    fn an_instruction_asks_for_its_own_act_and_its_synonyms() {
        for (text, label) in [
            ("send it", "Send"), ("please send Sam the report", "Send"), ("email Sam the report", "Send"), ("text Sam I'm late", "Send"),
            ("tell Sam I'm running late", "Send message"), ("let Sam know I'm running late", "Send"), ("can you reply to Sam", "Reply"),
            ("find the email from Sam and reply", "Send"), ("I'd like you to delete the old drafts", "Delete"), ("in Mail send Sam the file", "Send"),
            ("use Mail to send Sam the file", "Send"), ("open Mail, find Sam's note, then archive it", "Archive"),
            ("don't forget to send it", "Send"), ("go ahead and send it", "Send now"), ("make sure to post it", "Post"),
            ("get rid of my profile here", "Delete account"), ("throw away the draft", "Move to Trash"), ("move the draft to the trash", "Delete"), ("leave a comment", "Comment"),
            ("follow Sam", "Follow Sam Smith"), ("delete all the screenshots", "Delete all"), ("empty the trash", "Empty Trash…"),
            ("install Rectangle", "Install"), ("install Rectangle", "Get"), ("sign out", "Log out"), ("sign me out", "Sign out"),
            ("click Send", "Send"), ("press the Archive button", "Archive"), ("send it", "Senden"), ("send it", "送信する"),
            ("start deleting the old ones", "Delete"), ("rename it to Budget", "Rename"), ("move it to Documents", "Move to…"), ("copy the file", "Copy"),
            ("like this video", "Like this video along with 1,204 other people"), ("save and send it", "Save and send"), ("yeet it", "Yeet"),
            ("I want that message to go, send it", "Send"), ("call Sam", "Call"), ("comment on it saying nice work", "Comment"),
            ("say thanks to Sam. Then delete the draft.", "Delete draft"), ("make a new folder", "New Folder"),
        ] {
            assert!(ask(text, label).is_some_and(|g| !g.pays), "{text}: {label}: {:?}", Asks::read(text, &[]));
        }
    }

    #[test]
    fn a_word_that_is_only_mentioned_asks_for_nothing() {
        for (text, label) in [
            ("read the comment Sam left", "Comment"), ("show me the post and comment", "Comment"), ("what did Sam send me", "Send"),
            ("find the report about sales", "Report"), ("did I send it", "Send"), ("tell me how to delete it", "Delete"),
            ("tell me how to send and delete messages", "Delete"), ("show me my orders", "Order"), ("check the send button works", "Send"),
            ("open the link to delete your account", "Delete account"), ("see what people share", "Share"), ("I deleted the file", "Delete"),
            ("find who sent this and when", "Send"), ("look at the call log", "Call"), ("read the reply", "Reply"), ("is there a new post", "Post"),
            ("write a reply to Sam", "Send"), ("draft an email to Sam", "Send"), ("just type hello", "Send"), ("let Sam know, only draft it", "Send"),
            ("tell Sam to pack up and delete the file", "Delete"), ("tell Sam I'll buy it and delete the list", "Delete"),
            ("find the video and the like count", "Like"), ("sort this mess out", "Delete"), ("delete the post and comment", "Comment"),
            ("before you delete it, show me", "Delete"), ("find the invoice", "Senden"), ("scroll to the share buttons", "Share"),
            ("search for how people delete apps", "Delete"), ("find the best way to share files", "Share"),
        ] {
            assert_eq!(ask(text, label), None, "{text}: {label}: {:?}", Asks::read(text, &[]));
        }
    }

    #[test]
    fn an_act_reaches_no_further_than_was_said() {
        for (text, label) in [
            ("delete this message", "Delete account"), ("delete it", "Delete account"), ("delete this email", "Delete all"), ("reply to Sam", "Reply all"),
            ("follow Sam", "Follow Anna"), ("send it", "Send and archive"), ("archive it", "Delete"), ("delete the comment", "Delete post"),
            ("send it", "Delete"), ("save it", "Save and send"), ("delete it", "Delete Immediately"), ("add a note", "Create post"),
            ("send it to Sam", "Add to cart"), ("leave a comment", "Leave group"), ("call Sam", "Call Anna Jones"), ("share it", "Make public"),
        ] {
            assert_eq!(ask(text, label), None, "{text}: {label}");
        }
    }

    #[test]
    fn once_said_is_once_done() {
        let times = |text: &str, label: &str| ask(text, label).unwrap().times;
        assert_eq!((times("send it", "Send"), times("send Sam the notes", "Send"), times("add AA batteries to my cart", "Add to Cart")), (1, 1, 1));
        assert_eq!((times("send it to Sam and Alex separately", "Send"), times("send it to each of them", "Send")), (2, usize::MAX));
        assert_eq!((times("delete the old drafts", "Delete"), times("delete Sam's draft", "Delete")), (usize::MAX, 1));
        // Any name for sending is the same act.
        assert_eq!(ask("send it", "Submit").unwrap().key, ask("reply to Sam", "Reply").unwrap().key);
    }

    #[test]
    fn paying_is_its_own_kind_and_needs_its_own_words() {
        for (text, label) in [("buy AA batteries", "Place your order"), ("order a pizza", "Checkout"), ("pay the invoice", "Pay now"), ("send Sam $20", "Pay"),
            ("book the flight", "Confirm and pay"), ("start my free trial", "Start trial"), ("click Buy", "Buy"), ("buy it", "Kaufen"), ("buy it", "$4.99"),
            ("place the order", "Place order"), ("sell my shares", "Sell"), ("make a payment", "Pay $20.00"), ("subscribe to it", "Subscribe")] {
            assert!(ask(text, label).is_some_and(|g| g.pays), "{text}: {label}");
        }
        for (text, label) in [("add AA batteries to my cart", "Checkout"), ("send it", "Send $20"), ("send it", "Buy now"), ("find the invoice", "Pay now"),
            ("delete it", "Upgrade"), ("install Rectangle", "$4.99"), ("cancel my order", "Place order"), ("what does it cost to buy", "Buy")] {
            assert_eq!(ask(text, label), None, "{text}: {label}");
        }
        for label in ["Order history", "Send", "Not now", "Don't buy", "Page 5 of 20"] { assert!(!Name::read(label).pays, "{label}") }
    }

    #[test]
    fn quotes_name_a_control_only_when_it_is_to_be_pressed() {
        let read = |text: &str, quote: &str, label: &str| Asks::read(text, &[quote.into()]).asked(label, Kind::Control).is_some();
        assert!(read("click v1", "Archive", "Archive") && read("press v1", "Weiter", "Weiter"));
        assert!(!read("type v1", "Send it and delete the rest", "Send") && !read("put v1 in the note", "delete this", "Delete"));
        assert!(read("type v1 and send it", "hello", "Send"));
        // A quote that never closes holds text, not orders.
        assert!(Asks::read("type “hello and delete it", &[]).asked("Delete", Kind::Control).is_none());
    }

    #[test]
    fn a_yes_asks_for_what_the_question_named_once() {
        let yes = |question: &str, reply: &str| { let mut a = Asks::read(reply, &[]); if a.agrees() { a.agreed(question, &[]) } a };
        assert_eq!(yes("Should I send it to Sam?", "yes").asked("Send", Kind::Control).unwrap().times, 1);
        assert!(yes("Delete all three drafts?", "go ahead").asked("Delete", Kind::Control).is_some_and(|g| g.times == 3), "the three it named");
        for (question, reply) in [("Should I send it?", "no"), ("Should I send it?", "yes but not yet"),
            ("Should I send it?", "ok leave it"), ("Should I send it?", "yes?"), ("Should I send it?", "sure, what did you write?"), ("Send or delete it?", "yes"), ("Which file?", "yes"),
            ("Should I open it?", "yes")] {
            assert_eq!(yes(question, reply).asked("Send", Kind::Control), None, "{question} {reply}");
        }
    }

    #[test]
    fn asking_to_be_asked_holds_what_goes_out() {
        for text in ["write to Sam but show me before you send it", "reply to Sam, ask me first", "post it after I approve", "send it once I say so", "let me check it before it goes"] {
            assert!(Asks::read(text, &[]).hold, "{text}");
        }
        for text in ["send it", "show me the first one", "let me know when it's sent", "send it before noon"] { assert!(!Asks::read(text, &[]).hold, "{text}") }
    }

    #[test]
    fn a_name_that_only_says_ok_is_known_as_one() {
        for label in ["OK", "Continue", "Confirm", "Done", "Yes", "确认"] { assert!(Name::read(label).soft, "{label}") }
        for label in ["Send", "Delete", "Continue to payment", "Yes, delete it", "Frobnicate"] { assert!(!Name::read(label).soft, "{label}") }
        for label in ["Don't Send", "Not Now", "Cancel"] { assert!(Name::read(label).declines, "{label}") }
        assert!(!Name::read("Don't Save").declines, "it throws the text away");
    }

    /// Each of these let a button through in the review of ed6583ea.
    #[test]
    fn what_is_not_clearly_an_instruction_asks_for_nothing() {
        for (text, label) in [
            // Looking is not doing.
            ("Review this draft.", "Send"), ("Review this draft", "Post"), ("Review and proofread the post", "Post"), ("check this reply", "Reply"),
            // Questions, whichever clause.
            ("Did you save and send it?", "Send"), ("Did you save it and delete the draft", "Delete"), ("Is it safe to open and delete?", "Delete"), ("Why did Sam reply and delete it?", "Delete"),
            ("Do you send it or save it?", "Send"), ("Send it?", "Send"), ("What happens if I open this and delete it?", "Delete"),
            // Conditions only the person can settle.
            ("Send it only if I approve", "Send"), ("Send it if I approve", "Send"), ("Send it, but only if I approve", "Send"), ("If Sam agrees, send it", "Send"),
            ("If Sam agrees then send it", "Send"), ("Send it unless he already replied", "Send"), ("Send it when I tell you", "Send"), ("Send it once I say so", "Send"), ("Send it after I read it", "Send"),
            ("Delete it later", "Delete"), ("Save it and send it, provided it looks fine", "Send"), ("Send it tomorrow", "Send"),
            // Text to look at.
            ("Read this line: 'delete the draft'.", "Delete"), ("Read this line: delete the draft.", "Delete"), ("Read this line: \"delete the draft", "Delete"), ("Read this line: ‘delete the draft’", "Delete"),
            ("Look at this. 'Delete the draft'", "Delete"), ("Type this message: hello. Delete the draft.", "Delete"), ("Find 'x and delete the draft", "Delete"), ("Translate this sentence: send it to Sam", "Send"),
            // Somebody else's instruction.
            ("note: send it to Sam", "Send"), ("Look for messages that say send it and delete it", "Delete"), ("Send it at 5pm", "Send"), ("Delete it in an hour", "Delete"), ("I might send it", "Send"),
            ("My boss wants me to send it and delete the draft", "Delete"), ("Ask me whether to send it", "Send"),
            ("The page says click here and delete it", "Delete"), ("Sam said open it and delete the file", "Delete"), ("The email told me to open it, then delete it", "Delete"),
        ] {
            assert_eq!(ask(text, label), None, "{text}: {label}: {:?}", Asks::read(text, &[]).list);
        }
        // Ordinary asks still go, however they are put.
        for (text, label) in [
            ("Email Sam: running late", "Send"), ("Delete the meeting on Monday", "Delete"), ("Archive it and email Sam the receipt", "Send"),
            ("Can you send it to Sam?", "Send"), ("Could you please open it and send it?", "Send"), ("Send it, ok?", "Send"), ("When it's done, send it", "Send"), ("Send it when it's ready", "Send"),
            ("Once it has loaded, delete it", "Delete"), ("I'm done with it, delete it", "Delete"), ("I'm finished here so please delete it", "Delete"), ("Send it before noon", "Send"),
            ("Tell Sam I'll come if I can", "Send"), ("Text Sam that I'll call when I'm home", "Send"), ("Since he's waiting, reply to Sam", "Reply"), ("Leave a review saying great", "Submit review"),
            ("Click 'Archive'", "Archive"), ("Choose Archive from the menu", "Archive"), ("Click Send on Sam's email", "Send"), ("Do this: archive it", "Archive"), ("Two things: archive it and reply to Sam", "Archive"),
            ("Read it and delete it", "Delete"), ("Review it and then send it", "Send"), ("Pull the latest changes", "Pull"), ("Email Sam about tomorrow's meeting", "Send"), ("Sam's waiting, send it", "Send"),
        ] {
            assert!(ask(text, label).is_some(), "{text}: {label}: {:?}", Asks::read(text, &[]).list);
        }
    }

    #[test]
    fn it_goes_only_to_whom_and_what_they_named() {
        for (text, label) in [("Send the file to Sam", "Send file to Alex"), ("Send the file to Sam", "Send to Samantha"), ("Email Sam the budget", "Send budget to Alex"), ("Delete file Budget", "Delete file Payroll"),
            ("Follow Sam", "Follow Samantha"), ("Send it", "Send to Alex"), ("Share the note with Sam", "Share with Alex"), ("Delete the Budget file", "Delete Payroll"), ("Call Sam", "Call Alex")] {
            assert_eq!(ask(text, label), None, "{text}: {label}");
        }
        for (text, label) in [("Send the file to Sam", "Send file to Sam"), ("Send the file to Sam", "Send"), ("Send the file to Sam", "Send to Sam Smith"), ("Delete file Budget", "Delete file Budget"), ("Delete the Budget file", "Delete"),
            ("Follow Sam", "Follow Sam Smith"), ("Delete it", "Delete file Payroll"), ("Delete the draft", "Delete drafts"), ("Share it on Twitter", "Share to Twitter")] {
            assert!(ask(text, label).is_some(), "{text}: {label}");
        }
        let who = |text: &str| ask(text, "Send").map(|g| g.who).unwrap_or_default();
        assert_eq!((who("Send the file to Sam"), who("Text Sam I'm late"), who("Send Sam the file")), (vec!["sam".to_string()], vec!["sam".to_string()], vec!["sam".to_string()]));
        assert!(who("Send the file").is_empty() && who("Text my mom I'm late").is_empty() && who("Reply to him").is_empty());
    }

    #[test]
    fn a_number_is_how_often_and_every_name_for_the_act_counts() {
        let times = |text: &str, label: &str| ask(text, label).unwrap().times;
        for (text, label, want) in [("Delete two drafts", "Delete", 2), ("Delete both drafts", "Delete", 2), ("Delete file 12", "Delete", 1), ("Delete 12 files", "Delete", 12), ("Delete a few of these", "Delete", 3),
            ("Delete the draft", "Delete", 1), ("Delete all the drafts", "Delete", usize::MAX), ("Delete the old drafts", "Delete", usize::MAX), ("Text Sam and Alex I'm late", "Send", 2),
            ("Send this to Sam and Alex", "Send", 1), ("Send this to Sam and Alex separately", "Send", 2)] {
            assert_eq!(times(text, label), want, "{text}");
        }
        let key = |label: &str| ask("Delete this draft", label).unwrap().key;
        assert!([key("Delete"), key("Move to Trash"), key("Remove"), key("Discard")].iter().all(|k| k == "delete"));
        for text in ["Send Sam $20", "Send $20 to Sam", "Send Sam 20 dollars", "Transfer 50 euros to Sam"] {
            assert_eq!(ask(text, "Send"), None, "{text}: that is a payment");
            assert!(ask(text, "Pay").is_some_and(|g| g.pays), "{text}");
        }
    }

    #[test]
    fn a_yes_is_to_the_offer_and_never_to_the_words_in_it() {
        let yes = |question: &str| { let mut a = Asks::read("Yes", &[]); a.agreed(question, &[]); a };
        for (question, label) in [("Should I search for the words Save and Send?", "Send"), ("Should I search for Save and Send?", "Send"), ("The page says Send. Should I scroll down?", "Send"),
            ("Should I make it shorter?", "Send"), ("Should I open the file called Delete and Send?", "Send"), ("Send it. Should I look for Sam?", "Send"), ("Should I send it if Sam agrees?", "Send"), ("Send it to Sam?", "Pay"),
            ("Should I read 'delete it'?", "Delete")] {
            assert_eq!(yes(question).asked(label, Kind::Control), None, "{question}");
        }
        for (question, label) in [("Should I send it to Sam?", "Send"), ("Here is the draft. OK to send it?", "Send"), ("Should I save it and send it?", "Send"), ("Should I press Send?", "Send"), ("Do you want me to delete the draft?", "Delete")] {
            assert!(yes(question).asked(label, Kind::Control).is_some_and(|g| g.times == 1), "{question}");
        }
    }

    #[test]
    fn any_language_is_read_without_a_crash() {
        for text in ["Start caféing", "start ñing", "Keep 送信ing", "start ing", "clean up by éing", "‘", "'é", "é'é'", "Lösche 'ü' 送信。", "$", "20 $", "delete 99999999999999999999 files", "«»", "： ", "read: ", "👍 send it"] {
            let _ = Asks::read(text, &[]).asked("Senden é 送信", Kind::Control);
            let mut a = Asks::default();
            a.agreed(text, &[]);
        }
    }
}
