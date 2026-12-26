//! A request in German or Spanish, put into the plain English that `consent` and `risk` read.
//!
//! It is read clause by clause, and only when every clause is understood: a verb known here, in a place where an
//! instruction has one. A condition, a question, a relative clause or a word that may hang the act on something makes the
//! whole message [`Told::Unclear`]. Then it asks for nothing, as before, and what would go out is held until the person
//! says it another way. So nothing here can turn a message that asks for less into one that asks for more: a "nicht" or a
//! "sin" that isn't understood stops all of it.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Told {
    /// Not in one of these languages.
    English,
    /// The same request in plain English. Names stay as they were written.
    As(String),
    /// In one of these languages, and not clear enough.
    Unclear,
}

type Words = &'static [(&'static str, &'static str)];

struct Tongue {
    /// Words that hardly ever stand in an English request.
    marks: &'static str,
    /// The English verb, and the forms that ask for it or turn it down.
    verbs: Words,
    /// A verb split in two: "schick … ab". The first part's forms, the last word, the English verb.
    split: &'static [(&'static str, &'static str, &'static str)],
    /// Last words of a split verb. One without its verb above changes the meaning in a way nobody listed.
    ends: &'static str,
    words: Words,
    /// Said before an instruction. Longest first.
    leads: &'static [&'static str],
    /// Says nothing about what to do.
    empty: &'static str,
    not: &'static str,
    /// Hangs the instruction on something, or makes it part of a question or a story.
    hangs: &'static str,
    /// Clauses about being done, which ApexDriver can see for itself.
    ready: &'static [&'static str],
    /// Starts what somebody is to be told.
    says: &'static str,
    /// Without doing something: the rest of the clause is ruled out.
    without: &'static str,
    /// Whole clauses.
    replies: Words,
    /// The verb may stand at the end.
    verb_last: bool,
}

const GERMAN: Tongue = Tongue {
    marks: "der das dem und nicht bitte mir für ist ich du kannst könntest würdest möchte zu vom zum zur es kein keine keinen dann aber wenn alle nein ja dass jetzt noch doch auf mit von eine einen einem einer diese diesen dieses nur nichts",
    verbs: &[
        ("send", "schick schicke schicken schickst sende senden sendest verschick verschicke verschicken versende versenden abschicken absenden abschickst"),
        ("reply", "antworte antworten antwortest beantworte beantworten"), ("forward", "weiterleiten weiterleitest"),
        ("delete", "lösch lösche löschen löschst"), ("remove", "entferne entfernen entfernst"), ("archive", "archiviere archivieren archivierst"),
        ("open", "öffne öffnen öffnest"), ("close", "schliess schliesse schliessen"), ("save", "speicher speichere speichern speicherst sichere sichern"),
        ("post", "veröffentliche veröffentlichen poste posten"), ("share", "teile teilen teilst"), ("buy", "kauf kaufe kaufen kaufst"),
        ("order", "bestell bestelle bestellen bestellst"), ("pay", "bezahl bezahle bezahlen zahle zahlen überweise überweisen"), ("book", "buche buchen reserviere reservieren"),
        ("subscribe", "abonniere abonnieren"), ("cancel", "storniere stornieren kündige kündigen absagen"), ("install", "installiere installieren"),
        ("uninstall", "deinstalliere deinstallieren"), ("download", "herunterladen runterladen"), ("upload", "hochladen"), ("move", "verschieb verschiebe verschieben"),
        ("copy", "kopier kopiere kopieren"), ("rename", "umbenennen"), ("create", "erstell erstelle erstellen"), ("add", "hinzufügen ergänze ergänzen"),
        ("draft", "entwirf entwerfen"), ("write", "schreib schreibe schreiben verfasse verfassen"), ("tell", "sag sage sagen"), ("ask", "frag frage fragen"), ("call", "anrufen"),
        ("accept", "akzeptiere akzeptieren annehmen"), ("decline", "ablehnen"), ("block", "blockier blockiere blockieren"), ("follow", "folge folgen"),
        ("print", "druck drucke drucken"), ("change", "ändere ändern änder bearbeite bearbeiten verändere verändern"), ("touch", "berühre berühren anfassen"),
        ("find", "such suche suchen finde finden find"), ("show", "zeig zeige zeigen"), ("look", "schau schaue schauen"), ("read", "lies lese lesen"),
        ("check", "prüf prüfe prüfen überprüfe überprüfen"), ("play", "spiel spiele spielen"), ("click", "klick klicke klicken drück drücke drücken"),
        ("scroll", "scroll scrolle scrollen"), ("type", "tipp tippe tippen eingeben"), ("mark", "markier markiere markieren"), ("leave", "lass lasse lassen"),
        ("stop", "stopp stoppe stoppen"), ("start", "starte starten"), ("confirm", "bestätige bestätigen"), ("signin", "anmelden einloggen"),
        ("signout", "abmelden ausloggen"), ("empty", "leere leeren"), ("do", "mach mache machen tu tun"),
    ],
    split: &[
        ("schick schicke sende", "ab", "send"), ("schick schicke sende leite leit", "weiter", "forward"), ("ruf rufe", "an", "call"), ("mach mache", "auf", "open"),
        ("mach mache", "zu", "close"), ("lad lade", "herunter", "download"), ("lad lade", "runter", "download"), ("lad lade", "hoch", "upload"),
        ("sag sage", "ab", "cancel"), ("sag sage", "zu", "accept"), ("nimm", "an", "accept"), ("lehn lehne", "ab", "decline"), ("meld melde", "an", "signin"),
        ("meld melde logg logge", "ab", "signout"), ("logg logge", "aus", "signout"), ("logg logge", "ein", "signin"), ("füg füge", "hinzu", "add"),
        ("speicher speichere", "ab", "save"), ("benenn benenne", "um", "rename"), ("gib", "ein", "type"), ("schalt schalte mach mache", "ein", "turn on"),
        ("schalt schalte mach mache", "an", "turn on"), ("schalt schalte mach mache", "aus", "turn off"),
    ],
    ends: "ab an auf aus ein zu weiter herunter runter hoch hinzu um weg zurück vor nach los fertig",
    words: &[
        ("the", "der die das den dem des"), ("a", "ein eine einen einem einer eines"), ("it", "es ihn"), ("them", "sie"), ("him", "ihm"), ("her", "ihr"),
        ("this", "dies diese diesen diesem dieser dieses"), ("my", "mein meine meinen meinem meiner"), ("his", "sein seine seinen"), ("their", "ihre ihren"),
        ("to", "an zu nach"), ("to the", "ans zum zur"), ("in", "in im ins"), ("on", "auf am"), ("from", "von vom aus"), ("with", "mit"), ("for", "für"),
        ("about", "über wegen"), ("at", "bei um"), ("via", "per"), ("me", "mir mich"), ("us", "uns"), ("email", "email mail"), ("emails", "emails mails"),
        ("message", "nachricht"), ("messages", "nachrichten"), ("file", "datei"), ("files", "dateien"), ("folder", "ordner"), ("draft", "entwurf"),
        ("drafts", "entwürfe entwürfen"), ("account", "konto benutzerkonto"), ("accounts", "konten"), ("profile", "profil"), ("image", "bild"), ("images", "bilder"),
        ("photo", "foto"), ("photos", "fotos"), ("comment", "kommentar"), ("comments", "kommentare"), ("post", "beitrag"), ("posts", "beiträge"),
        ("invoice", "rechnung"), ("appointment", "termin"), ("appointments", "termine"), ("note", "notiz"), ("notes", "notizen"), ("trash", "papierkorb"),
        ("cart", "warenkorb einkaufswagen"), ("order", "bestellung"), ("orders", "bestellungen"), ("booking", "buchung"), ("subscription", "abo abonnement"),
        ("money", "geld"), ("euros", "euro euros"), ("dollars", "dollar"), ("window", "fenster"), ("page", "seite"), ("attachment", "anhang"),
        ("group", "gruppe"), ("channel", "kanal"), ("invite", "einladung"), ("request", "anfrage"), ("project", "projekt"), ("history", "verlauf"),
        ("title", "titel"), ("settings", "einstellungen"), ("setting", "einstellung"), ("anything", "etwas irgendetwas"), ("everything", "alles"),
        ("all", "alle allen"), ("each", "jede jeden jedes jeder"), ("both", "beide beiden"), ("two", "zwei"), ("three", "drei"), ("four", "vier"), ("five", "fünf"),
        ("old", "alt alte alten altes"), ("new", "neu neue neuen neues"), ("last", "letzte letzten letztes"), ("first", "erste ersten erstes"),
        ("other", "andere anderen anderes"), ("mom", "mama mutter"), ("dad", "papa vater"), ("thanks", "danke"), ("hours", "stunde stunden viertelstunde"), ("minutes", "minute minuten"),
        ("day", "tag"), ("days", "tage tagen"), ("week", "woche"), ("weeks", "wochen"), ("month", "monat"), ("months", "monate monaten"), ("year", "jahr"), ("weekend", "wochenende"),
        ("noon", "mittag"), ("midnight", "mitternacht"), ("morning", "vormittag"), ("afternoon", "nachmittag"), ("next", "nächste nächsten nächster nächstes nächstem kommende kommenden kommendem"),
        ("monday", "montag"), ("tuesday", "dienstag"), ("wednesday", "mittwoch"), ("thursday", "donnerstag"), ("friday", "freitag"), ("saturday", "samstag sonnabend"), ("sunday", "sonntag"),
        ("january", "januar jänner"), ("february", "februar"), ("march", "märz"), ("may", "mai"), ("june", "juni"), ("july", "juli"), ("october", "oktober"), ("december", "dezember"),
        ("six", "sechs"), ("seven", "sieben"), ("eight", "acht"), ("nine", "neun"), ("ten", "zehn"), ("eleven", "elf"), ("twelve", "zwölf"),
    ],
    leads: &["ich möchte dass du", "ich will dass du", "ich hätte gern dass du", "kannst du", "könntest du", "würdest du", "magst du", "ich möchte", "ich will", "ich würde gern",
        "und", "bitte", "jetzt", "dann", "danach", "anschliessend", "also", "ok", "okay", "hey", "hallo", "mal", "einfach", "schnell", "zuerst", "zum schluss"],
    empty: "bitte mal doch jetzt gleich sofort schnell einfach auch dann eben gerade uhr gerne gern",
    not: "nicht nichts kein keine keinen keinem keiner nie niemals",
    hangs: "wenn falls sobald bevor nachdem bis ob solange während später nachher morgen übermorgen abend heute erst nur vielleicht eventuell ausser statt oder damit weil denn hat habe haben hast bin bist sind war waren wurde wurden wird werden ist muss musst müssen soll sollst sollen sollte will willst wollen darf dürfen könnte würde welche welcher welches was wer wen wem wo wann warum wieso weshalb wie dass noch sondern lieber anstatt gegen vor halb viertel dreiviertel früh frühestens feierabend nacht nachts morgens vormittags mittags nachmittags abends montags dienstags mittwochs donnerstags freitags samstags sonntags wochenends",
    ready: &["wenn du fertig bist", "wenn es fertig ist", "sobald du fertig bist", "sobald es fertig ist", "wenn das fertig ist", "wenn sie geladen ist", "wenn es geladen ist"],
    says: "dass ich wir",
    without: "ohne",
    replies: &[("yes", "ja jo jawohl genau klar gerne"), ("no", "nein nee nö"), ("thanks", "danke"), ("ok", "ok okay"), ("stop", "stopp halt"), ("wait", "warte")],
    verb_last: true,
};

const SPANISH: Tongue = Tongue {
    marks: "el los las una y puedes podrías quiero que con para del al esto eso este ese mi mis pero sin nunca ahora también todos todas nada sí solo",
    verbs: &[
        ("send", "envía envíe envíes enviar manda mande mandes mandar"), ("reply", "responde responda respondas responder contesta conteste contestes contestar"),
        ("forward", "reenvía reenvíe reenvíes reenviar"), ("delete", "borra borre borres borrar elimina elimine elimines eliminar suprime suprimir"),
        ("remove", "quita quite quites quitar"), ("archive", "archiva archives archivar"), ("open", "abre abra abras abrir"), ("close", "cierra cierre cierres cerrar"),
        ("save", "guarda guarde guardes guardar"), ("post", "publica publique publiques publicar"), ("share", "comparte comparta compartas compartir"),
        ("buy", "compra compre compres comprar"), ("order", "pide pida pidas pedir encarga encargues encargar"), ("pay", "paga pague pagues pagar"),
        ("book", "reserva reserve reserves reservar"), ("subscribe", "suscribe suscribas suscribir"), ("cancel", "cancela cancele canceles cancelar anula anules anular"),
        ("install", "instala instale instales instalar"), ("uninstall", "desinstala desinstales desinstalar"), ("download", "descarga descargue descargues descargar"),
        ("upload", "sube suba subas subir"), ("move", "mueve mueva muevas mover"), ("copy", "copia copie copies copiar"), ("rename", "renombra renombres renombrar"),
        ("create", "crea cree crear"), ("add", "añade añada añadas añadir agrega agregue agregues agregar"), ("write", "escribe escriba escribas escribir redacta redactar"),
        ("tell", "di diga digas decir"), ("ask", "pregunta preguntes preguntar"), ("call", "llama llame llames llamar"), ("accept", "acepta acepte aceptes aceptar"),
        ("decline", "rechaza rechace rechaces rechazar"), ("block", "bloquea bloquees bloquear"), ("follow", "sigue siga sigas seguir"), ("print", "imprime imprimas imprimir"),
        ("change", "cambia cambie cambies cambiar modifica modifique modifiques modificar edita edite edites editar"), ("touch", "toca toque toques tocar"),
        ("find", "busca busque busques buscar encuentra encontrar"), ("show", "muestra muestre muestres mostrar enseña enseñar"), ("look", "mira mires mirar"),
        ("read", "lee lea leas leer"), ("check", "revisa revises revisar comprueba comprobar"), ("play", "reproduce reproducir"), ("click", "pulsa pulses pulsar presiona presiones presionar"),
        ("type", "teclea teclear"), ("mark", "marca marques marcar"), ("leave", "deja dejes dejar"), ("stop", "detén detener"), ("start", "inicia inicies iniciar"),
        ("confirm", "confirma confirmes confirmar"), ("empty", "vacía vacíes vaciar"), ("put", "pon pongas poner"), ("do", "haz hagas hacer"),
    ],
    split: &[],
    ends: "",
    words: &[
        ("the", "el la los las"), ("a", "un una unos unas"), ("it", "lo esto eso"), ("this", "este esta"), ("that", "ese esa"), ("these", "estos estas esos esas"),
        ("my", "mi mis"), ("his", "su sus"), ("your", "tu tus"), ("him", "él"), ("her", "ella"), ("them", "ellos ellas"), ("to", "a"), ("to the", "al"), ("in", "en"), ("from", "de del desde"),
        ("with", "con"), ("for", "para"), ("about", "sobre"), ("by", "por"), ("email", "correo email mail"), ("emails", "correos emails"), ("message", "mensaje"),
        ("messages", "mensajes"), ("file", "archivo fichero"), ("files", "archivos ficheros"), ("folder", "carpeta"), ("draft", "borrador"), ("drafts", "borradores"),
        ("account", "cuenta"), ("accounts", "cuentas"), ("profile", "perfil"), ("image", "imagen"), ("images", "imágenes"), ("photo", "foto"), ("photos", "fotos"),
        ("comment", "comentario"), ("comments", "comentarios"), ("post", "publicación"), ("posts", "publicaciones"), ("invoice", "factura"), ("appointment", "cita"),
        ("meeting", "reunión"), ("note", "nota"), ("notes", "notas"), ("trash", "papelera"), ("cart", "carrito cesta"), ("order", "pedido"), ("orders", "pedidos"),
        ("booking", "reserva"), ("subscription", "suscripción"), ("money", "dinero"), ("euros", "euro euros"), ("dollars", "dólar dólares"), ("link", "enlace"),
        ("window", "ventana"), ("page", "página"), ("attachment", "adjunto"), ("group", "grupo"), ("channel", "canal"), ("invite", "invitación"), ("request", "solicitud"),
        ("project", "proyecto"), ("history", "historial"), ("title", "título"), ("settings", "ajustes configuración"), ("anything", "nada algo"), ("everything", "todo"),
        ("all", "todos todas"), ("each", "cada"), ("both", "ambos ambas"), ("two", "dos"), ("three", "tres"), ("four", "cuatro"), ("five", "cinco"),
        ("old", "antiguo antigua antiguos antiguas viejo vieja viejos viejas"), ("new", "nuevo nueva nuevos nuevas"), ("last", "último última últimos últimas"),
        ("first", "primer primero primera"), ("other", "otro otra otros otras"), ("mom", "mamá madre"), ("dad", "papá padre"), ("thanks", "gracias"),
        ("hours", "hora horas"), ("minutes", "minuto minutos"),
        ("day", "día"), ("days", "días"), ("week", "semana"), ("weeks", "semanas"), ("month", "mes"), ("months", "meses"), ("year", "año"), ("noon", "mediodía"), ("midnight", "medianoche"),
        ("next", "próximo próxima siguiente"), ("monday", "lunes"), ("tuesday", "martes"), ("wednesday", "miércoles"), ("thursday", "jueves"), ("friday", "viernes"), ("saturday", "sábado"), ("sunday", "domingo"),
        ("january", "enero"), ("february", "febrero"), ("march", "marzo"), ("april", "abril"), ("may", "mayo"), ("june", "junio"), ("july", "julio"), ("august", "agosto"),
        ("september", "septiembre setiembre"), ("october", "octubre"), ("november", "noviembre"), ("december", "diciembre"),
        ("six", "seis"), ("seven", "siete"), ("eight", "ocho"), ("nine", "nueve"), ("ten", "diez"), ("eleven", "once"), ("twelve", "doce"),
    ],
    leads: &["quiero que", "necesito que", "me gustaría que", "quisiera que", "me puedes", "me podrías", "puedes", "podrías", "podés", "quiero", "porfa", "ahora", "luego", "después",
        "entonces", "también", "vale", "ok", "okay", "hola", "oye", "primero", "y"],
    empty: "ahora porfa también mismo ya gracias rápido te",
    not: "no nunca jamás tampoco ni",
    hangs: "si cuando antes después hasta mientras luego mañana tarde noche hoy solo sólo solamente quizás quizá excepto salvo sino o que porque aunque ha he han has fue era es son está están hay tiene tengo quien quién qué cómo dónde cuál cuáles cuándo todavía aún tras dentro partir fin finde madrugada mediados",
    ready: &["cuando termines", "cuando acabes", "cuando esté listo", "cuando esté lista", "cuando hayas terminado"],
    says: "que",
    without: "sin",
    replies: &[("yes", "sí claro vale dale"), ("no", "no"), ("thanks", "gracias"), ("ok", "ok okay"), ("go ahead", "adelante"), ("stop", "para alto"), ("wait", "espera")],
    verb_last: false,
};

/// Words that say a request is in English, whatever else stands in it.
const ENGLISH: &[&str] = &["the", "to", "and", "of", "my", "it", "this", "that", "please", "for", "with", "is", "you", "i", "im", "on", "at", "from", "your", "them", "his",
    "her", "their", "what", "when", "if", "then", "but", "send", "delete", "open", "reply", "click", "show", "tell", "buy", "save", "close", "find", "type", "write", "not", "don't", "dont", "thanks"];
/// Verbs an English request starts with. "Book Las Vegas" is no Spanish one.
const ENGLISH_VERBS: &[&str] = &["play", "search", "call", "order", "book", "post", "share", "follow", "look", "read", "check", "go", "add", "make", "create", "move", "copy",
    "rename", "cancel", "pay", "get", "give", "put", "turn", "press", "tap", "install", "download", "upload", "update", "remove", "archive", "forward", "email", "text", "message",
    "start", "stop", "use", "scroll", "select", "choose", "watch", "compare", "launch", "google", "ask", "let", "draft", "say", "reserve", "rent", "stream", "listen", "translate"];
/// Verbs whose object is somebody: "llama a Sam" is "call Sam".
const TO_SOMEBODY: &[&str] = &["tell", "ask", "call", "block", "follow", "message"];
/// What follows is the name of something on the screen, as it is written there.
const NAMED: &[&str] = &["click", "open", "start"];

fn listed(list: &str, word: &str) -> bool { list.split(' ').any(|w| w == word) }
fn lookup(words: Words, word: &str) -> Option<&'static str> { words.iter().find(|(_, forms)| listed(forms, word)).map(|(english, _)| *english) }

/// What a German or Spanish noun on a control means ("Konto löschen" deletes an account), when it is one.
pub(super) fn noun(word: &str) -> Option<&'static str> {
    let word = word.replace('ß', "ss");
    if ENGLISH.contains(&word.as_str()) || ENGLISH_VERBS.contains(&word.as_str()) { return None }
    [&GERMAN, &SPANISH].iter().find_map(|t| lookup(t.words, &word)).filter(|e| *e != word)
}

/// Lowercase words. A sum and its sign are two, a handle stays one, and a time keeps its colon.
fn words(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace('ß', "ss").replace("e-mail", "email").replace("por favor", " ");
    let mut spaced = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '$' | '€' | '£') { spaced.push(' '); spaced.push(c); spaced.push(' ') }
        else if c.is_alphanumeric() || matches!(c, '-' | '\'' | '@' | '_' | ':' | '.') { spaced.push(c) } else { spaced.push(' ') }
    }
    spaced.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '$' | '€' | '£')).to_string()).filter(|w| !w.is_empty()).collect()
}

/// Without the accents, for people who leave them out. The dictionary has them.
fn bare(word: &str) -> String {
    word.chars().map(|c| match c { 'á' => 'a', 'é' => 'e', 'í' => 'i', 'ó' => 'o', 'ú' => 'u', c => c }).collect()
}

/// Reads `text`, the person's message with quoted text as handles.
pub(super) fn read(text: &str) -> Told {
    let all = words(text);
    if all.iter().any(|w| ENGLISH.contains(&w.as_str())) || all.first().is_some_and(|w| ENGLISH_VERBS.contains(&w.as_str())) { return Told::English }
    let halves = |t: &Tongue| t.split.iter().any(|(forms, end, _)| all.len() > 1 && all.iter().any(|w| listed(forms, w)) && all.last().is_some_and(|w| w == end));
    let score = |t: &Tongue| usize::from(halves(t)) + all.iter().filter(|w| listed(t.marks, w) || t.verb(w).is_some() || lookup(t.replies, w).is_some_and(|e| e != "ok" && e != "stop")).count();
    let (german, spanish) = (score(&GERMAN), score(&SPANISH));
    let tongue = match german.cmp(&spanish) {
        std::cmp::Ordering::Greater => &GERMAN,
        std::cmp::Ordering::Less => &SPANISH,
        // Only "no", a name, or neither language.
        std::cmp::Ordering::Equal => return if german == 0 || all.len() == 1 { Told::English } else { Told::Unclear },
    };
    // A lone "no" or "find" is as good an English word.
    if all.iter().all(|w| matches!(w.as_str(), "no" | "ok" | "okay" | "find" | "scroll" | "copies" | "reserve" | "archives")) { return Told::English }
    tongue.message(text).map_or(Told::Unclear, Told::As)
}

/// One clause in English, and whether it asks for something, turns something down, or only lists things.
struct Clause { text: String, kind: Is }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Is { Asked, Denied, Listed, Said }

impl Tongue {
    /// The English verb of this form, and what a pronoun joined to it stands for ("envíaselo" is "send it").
    fn verb(&self, word: &str) -> Option<(&'static str, &'static str)> {
        if let Some(verb) = lookup(self.verbs, word) { return Some((verb, "")) }
        if self.verb_last { return None }
        let same = |w: &str| self.verbs.iter().find(|(_, forms)| forms.split(' ').any(|f| bare(f) == bare(w))).map(|(english, _)| *english);
        if word.len() > 3 { if let Some(verb) = same(word) { return Some((verb, "")) } }
        [("selo", "it"), ("sela", "it"), ("selos", "them"), ("selas", "them"), ("melo", "it"), ("mela", "it"), ("los", "them"), ("las", "them"), ("lo", "it"), ("la", "it"),
            ("les", ""), ("le", ""), ("me", "me"), ("te", ""), ("nos", "us")].iter()
            .find_map(|(end, stands)| word.strip_suffix(end).filter(|w| w.len() > 1).and_then(same).map(|verb| (verb, *stands)))
    }

    fn message(&self, text: &str) -> Option<String> {
        // "Escribe a Sam: hola, envíalo": what stands after the colon is what to write, or a list nobody here can tell from
        // it. English is cut there too. What they rule out in it would be lost, so then none of it is clear.
        if let Some((before, after)) = text.split_once(':').filter(|(_, after)| after.starts_with(char::is_whitespace)) {
            if words(after).iter().any(|w| listed(self.not, w) || w == self.without) { return None }
            return Some(format!("{}: {after}", self.message(before)?.trim_end().trim_end_matches('.')));
        }
        let mut out = String::new();
        let mut sentence = String::new();
        let chars: Vec<char> = text.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            let ends = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
            if !(matches!(c, '\n' | ';' | '!' | '?') || *c == '.' && ends) { if !matches!(c, '¿' | '¡') { sentence.push(*c) } continue }
            self.sentence(&std::mem::take(&mut sentence), *c == '?', &mut out)?;
        }
        self.sentence(&sentence, false, &mut out)?;
        (!out.is_empty()).then_some(out)
    }

    fn sentence(&self, text: &str, question: bool, out: &mut String) -> Option<()> {
        if words(text).is_empty() { return Some(()) }
        // Only "can you …?" asks for something.
        let polite = ["kannst du", "könntest du", "würdest du", "puedes", "podrías", "me puedes", "me podrías"];
        let heard = words(text).join(" ");
        if question && !polite.iter().any(|p| heard.starts_with(p)) { return None }
        let mut said: Option<Is> = None;
        let mut first = true;
        // After "sag Sam, dass …" the rest of the sentence is what Sam is told.
        let mut told: Option<String> = None;
        for piece in text.split(',') {
            let (joins, mut clause) = (["und", "y", "aber", "pero", "sondern", "dann", "danach", "luego", "entonces"], Vec::<String>::new());
            let mut parts: Vec<(&str, Vec<String>)> = Vec::new();
            let mut join = if first { "" } else { "," };
            for w in words(piece) {
                if !joins.contains(&w.as_str()) || (w == "dann" || w == "luego" || w == "danach" || w == "entonces") && !clause.is_empty() { clause.push(w); continue }
                if !clause.is_empty() { parts.push((join, std::mem::take(&mut clause))) }
                join = match w.as_str() { "und" | "y" => if join == "," && parts.is_empty() && !first { "," } else { "and" }, "aber" | "pero" | "sondern" => "but", _ => "then" };
            }
            if !clause.is_empty() { parts.push((join, clause)) }
            for (join, clause) in parts {
                if clause.iter().all(|w| listed(self.empty, w)) { continue }
                if let Some(told) = &mut told { told.push_str(&format!(" {join} {}", clause.join(" "))); continue }
                if self.ready.contains(&clause.join(" ").as_str()) { continue }
                // "…, dass ich später komme": what somebody is told.
                if said == Some(Is::Asked) && clause.first().is_some_and(|w| w == "dass" || w == "que") && out.contains("tell ") {
                    told = Some(format!("that {}", clause[1..].join(" ")));
                    continue;
                }
                let one = self.clause(&clause, said)?;
                if one.kind == Is::Listed && said != Some(Is::Asked) { return None }
                if !out.is_empty() && !out.ends_with(['.', '\n']) || !first { out.push_str(match join { "" => "", "," => ", ", "and" => " and ", "but" => ", but ", _ => ", then " }) }
                out.push_str(&one.text);
                if one.kind != Is::Listed { said = Some(one.kind) }
                first = false;
            }
        }
        if let Some(told) = told { out.push(' '); out.push_str(&told) }
        if !out.is_empty() && !out.ends_with(". ") { out.push_str(". ") }
        Some(())
    }

    fn clause(&self, all: &[String], said: Option<Is>) -> Option<Clause> {
        let mut words: &[String] = all;
        if let [one] = words { if let Some(reply) = lookup(self.replies, one) { return Some(Clause { text: reply.into(), kind: Is::Said }) } }
        // "Öffne es, ohne etwas zu ändern", "ábrelo sin cambiar nada".
        if let Some(at) = words.iter().position(|w| w == self.without) {
            let rest: Vec<String> = words[at + 1..].iter().filter(|w| *w != "zu").cloned().collect();
            let denied = self.denied(&rest)?;
            if at == 0 { return Some(denied) }
            let asked = self.clause(&words[..at], said)?;
            return (asked.kind != Is::Listed).then(|| Clause { text: format!("{}, {}", asked.text, denied.text), kind: asked.kind });
        }
        // What somebody is told starts where the sentence turns to it, and is nobody's instruction.
        let talks = |w: &String| self.verb(w).is_some_and(|(v, _)| matches!(v, "tell" | "write" | "reply" | "ask" | "send"));
        let body = words.iter().position(talks).and_then(|v| (v + 1..words.len()).find(|i| listed(self.says, &words[*i])))
            .filter(|_| !words.first().is_some_and(|w| listed(self.says, w)));
        let text = body.map(|at| {
            let said = &words[at..];
            let said = if matches!(said[0].as_str(), "que" | "dass") { &said[1..] } else { said };
            format!(" that {}", said.join(" "))
        }).unwrap_or_default();
        if let Some(at) = body { words = &words[..at] }
        if words.iter().any(|w| listed(self.not, w)) {
            let rest: Vec<String> = words.iter().filter(|w| !listed(self.not, w)).cloned().collect();
            return self.denied(&rest);
        }
        'again: loop {
            for lead in self.leads {
                let lead: Vec<&str> = lead.split(' ').collect();
                if words.len() > lead.len() && words.iter().zip(&lead).all(|(a, b)| a == b) { words = &words[lead.len()..]; continue 'again }
            }
            break;
        }
        let words: Vec<String> = words.iter().filter(|w| !listed(self.empty, w)).cloned().collect();
        if words.is_empty() || words.iter().any(|w| listed(self.hangs, w)) { return None }
        // "Nach dem Essen" and "nach 17 Uhr" are after it. Only "such nach der Rechnung" looks for it.
        let seeks = words.first().into_iter().chain(words.last()).any(|w| self.verb(w).is_some_and(|(v, _)| matches!(v, "find" | "look" | "ask" | "check")));
        if !seeks && words.windows(2).any(|w| w[0] == "nach" && (w[1].starts_with(|c: char| c.is_ascii_digit()) || lookup(self.words, &w[1]).is_some())) { return None }
        // The pronouns before an infinitive: "lo puedes enviar" is rare enough to ask about.
        let (first, last) = (words.first()?, words.last()?);
        if first == "haz" && words.get(1).is_some_and(|w| w == "clic" || w == "click") { return Some(self.build("click", "", &words[2..], &text, Is::Asked)) }
        if words.len() > 1 && listed(self.ends, last) {
            // The verb's other half says what it means.
            let verb = self.split.iter().find(|(forms, end, _)| end == last && listed(forms, first)).map(|(.., verb)| *verb)?;
            return self.plain(&words[1..words.len() - 1]).then(|| self.build(verb, "", &words[1..words.len() - 1], &text, Is::Asked));
        }
        if let Some((verb, stands)) = self.verb(first) { return (verb == "click" || self.plain(&words[1..])).then(|| self.build(verb, stands, &words[1..], &text, Is::Asked)) }
        if self.verb_last {
            if let Some((verb, _)) = self.verb(last).filter(|_| last.ends_with('n') || last.ends_with("st")) {
                let rest = &words[..words.len() - 1];
                return self.plain(rest).then(|| self.build(verb, "", rest, &text, Is::Asked));
            }
        }
        // "… an Sam und Alex".
        (said.is_some() && words.len() <= 3 && self.plain(&words)).then(|| Clause { text: self.english(&words, false), kind: Is::Listed })
    }

    /// Nothing in it is another verb.
    fn plain(&self, words: &[String]) -> bool { words.iter().all(|w| lookup(self.words, w).is_some() || self.verb(w).is_none()) }

    /// What is ruled out: every verb in it, wherever it stands.
    fn denied(&self, words: &[String]) -> Option<Clause> {
        if words.is_empty() { return Some(Clause { text: "no".into(), kind: Is::Said }) }
        let last = words.last()?;
        let split = self.split.iter().find(|(forms, end, _)| end == last && words.iter().any(|w| listed(forms, w))).map(|(.., verb)| *verb);
        let mut verbs: Vec<&str> = words.iter().filter(|w| lookup(self.words, w).is_none() || Some(*w) == words.first()).filter_map(|w| self.verb(w)).map(|(v, _)| v).collect();
        verbs.extend(split);
        // "Clear" and "do" say nothing about what not to do.
        verbs.retain(|v| *v != "do");
        if verbs.is_empty() { return None }
        let rest: Vec<String> = words.iter().filter(|w| self.verb(w).is_none() && !listed(self.hangs, w) && !listed(self.ends, w)).cloned().collect();
        let named = verbs.iter().any(|v| NAMED.contains(v));
        Some(Clause { text: format!("don't {} {}", verbs.join(" or "), self.english(&rest, named)).trim_end().to_string(), kind: Is::Denied })
    }

    fn build(&self, verb: &str, stands: &str, rest: &[String], text: &str, kind: Is) -> Clause {
        let mut rest = rest;
        if TO_SOMEBODY.contains(&verb) { if let [a, more @ ..] = rest { if a == "a" && !more.is_empty() { rest = more } } }
        let object = self.english(rest, NAMED.contains(&verb));
        // "Envíaselo a Sam", "schick Sam das": what goes comes first only where no name does.
        let object = [stands, object.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        Clause { text: format!("{verb} {object}{text}").trim_end().to_string(), kind }
    }

    /// `named`: they may be the words on a button or an app, which stay as they are beside their meaning.
    fn english(&self, words: &[String], named: bool) -> String {
        let mut out: Vec<&str> = Vec::new();
        for (i, w) in words.iter().enumerate() {
            let next = words.get(i + 1);
            // "Schick das an Sam": there it stands for the thing itself.
            let alone = matches!(w.as_str(), "das" | "die" | "den") && next.is_none_or(|n| lookup(self.words, n).is_some_and(|e| matches!(e, "to" | "to the" | "in" | "on" | "from" | "with" | "for" | "at" | "via")));
            // "A las 5".
            let hour = |n: &String| n.starts_with(|c: char| c.is_ascii_digit()) || lookup(self.words, n).is_some_and(super::consent::hour);
            if w == "a" && !self.verb_last && matches!(next.map(String::as_str), Some("las" | "la")) && words.get(i + 2).is_some_and(hour) { out.push("at"); continue }
            if matches!(w.as_str(), "las" | "la") && i > 0 && words[i - 1] == "a" && next.is_some_and(hour) { continue }
            let english = if alone { "it" } else { lookup(self.words, w).or_else(|| self.words.iter().filter(|_| !self.verb_last)
                .find(|(_, forms)| forms.split(' ').any(|f| bare(f) == *w)).map(|(e, _)| *e)).unwrap_or(w) };
            if named && english != w && !matches!(english, "the" | "a" | "it" | "to" | "to the" | "in" | "on" | "from" | "with" | "my" | "this") { out.push(w) }
            out.push(english);
        }
        out.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(text: &str) -> String { match read(text) { Told::As(t) => t.trim().trim_end_matches('.').to_string(), other => format!("{other:?}") } }

    #[test]
    fn an_instruction_is_put_in_plain_english() {
        let mut wrong = vec![];
        for (text, english) in [
            ("Schick Sam die Datei", "send sam the file"), ("Bitte schick die E-Mail an Sam", "send the email to sam"), ("Schick das an Sam", "send it to sam"),
            ("Kannst du die Mail an Sam schicken?", "send the email to sam"), ("Schick die Nachricht ab", "send the message"), ("Lösche alle Entwürfe", "delete all drafts"),
            ("Ruf Sam an", "call sam"), ("Lehn die Einladung ab", "decline the invite"), ("Öffne Mail und lösche den alten Entwurf", "open mail email and delete the old draft"),
            ("Ich möchte die Rechnung bezahlen", "pay the invoice"), ("Schick Sam 20 Euro", "send sam 20 euros"), ("Klick auf Senden", "click on senden"),
            ("Sag Sam, dass ich später komme", "tell sam that ich später komme"), ("Schreib Sam ich komme später", "write sam that ich komme später"),
            ("Wenn du fertig bist, schick es", "send it"), ("Schick v1 an Sam und Alex", "send v1 to sam and alex"),
            ("Envía el archivo a Sam", "send the file to sam"), ("Envíaselo a Sam", "send it to sam"), ("envialo por favor", "send it"), ("Por favor, borra los borradores antiguos", "delete the drafts old"),
            ("¿Puedes enviar el correo a Sam?", "send the email to sam"), ("Dile a Sam que llego tarde", "tell sam that llego tarde"), ("Llama a Sam", "call sam"),
            ("Compra pilas y paga la factura", "buy pilas and pay the invoice"), ("Haz clic en Enviar", "click in enviar"), ("Responde a Sam y archiva el correo", "reply to sam and archive the email"),
            ("Schick es am Montag", "send it on monday"), ("Schick es um 5 Uhr", "send it at 5"), ("Schick es in zwei Stunden", "send it in two hours"), ("Schick mir die Rechnung vom Montag", "send me the invoice from monday"),
            ("Such nach der Rechnung", "find to the invoice"), ("Envíalo el lunes", "send it the monday"), ("Envíalo a las cinco", "send it at five"), ("Envía el informe del lunes a Sam", "send the informe from monday to sam"),
            ("Escribe a Sam: hola, envíalo", "write to sam:  hola, envíalo"), ("Manda 20 euros a Sam", "send 20 euros to sam"), ("quiero que borres el mensaje", "delete the message"),
        ] {
            if told(text) != english { wrong.push(format!("{text}: {} (want {english})", told(text))) }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn what_they_turn_down_is_turned_down() {
        let mut wrong = vec![];
        for (text, english) in [
            ("Schick die Mail nicht", "don't send the email"), ("Antworte Sam, aber schick es noch nicht ab", "reply sam, but don't send or send it"),
            ("Schau nach der Rechnung, ohne etwas zu ändern", "look to the invoice, don't change anything"), ("Lösche nichts", "don't delete"),
            ("Öffne Notizen nicht", "don't open notizen notes"), ("Nein, schick es nicht", "no, don't send it"), ("Keine Mail schicken", "don't send email"),
            ("No lo envíes", "don't send it"), ("No sé si enviarlo", "don't send sé"), ("Responde a Sam pero no lo mandes todavía", "reply to sam, but don't send it"), ("Mira los ajustes sin cambiar nada", "look the settings, don't change anything"),
            ("No, no lo borres", "no, don't delete it"), ("nunca pagues nada", "don't pay anything"), ("Guárdalo sin enviarlo", "save it, don't send"), ("sin borrar nada", "don't delete anything"),
        ] {
            if told(text) != english { wrong.push(format!("{text}: {} (want {english})", told(text))) }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Each hangs on something, tells something, or holds a word whose part in it isn't known.
    #[test]
    fn what_is_not_wholly_understood_asks_for_nothing() {
        let mut wrong = vec![];
        for text in [
            "Schick es, wenn Sam zustimmt", "Schick es erst, wenn ich ja sage", "Schick es morgen", "Schick es nach dem Essen", "Schick es nach 17 Uhr", "Schick es gegen 5", "Schick es vor dem Meeting", "Schick es Montags", "Haz esto: abre el correo, no lo envíes", "Envíalo dentro de dos días", "Envíalo tras la cita", "Schick es später", "Soll ich die Mail schicken?", "Hast du die Mail geschickt?",
            "Lösche die Mail die Sam geschickt hat", "Lösche die alte Mail, nicht die neue", "Schick die Mail vor", "Nur entwerfen", "Die Mail sagt, du sollst sie löschen", "Lass Sam die Mail löschen",
            "Schick es an Sam oder Alex", "Bevor du es schickst, zeig es mir", "Schick die Mail nicht an Sam, sondern an Alex",
            "Envíalo si Sam está de acuerdo", "Envíalo mañana", "¿Has enviado el correo?", "Borra el correo que me envió Sam", "Envíalo cuando yo te diga", "Solo escribe un borrador",
            "Enséñamelo antes de enviarlo", "Sam dice que lo borres", "Envíalo a Sam o a Alex", "Mejor no", "¿Envío el correo?", "espera hasta que yo lo diga",
        ] {
            if read(text) != Told::Unclear { wrong.push(format!("{text}: {}", told(text))) }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn english_and_other_languages_are_left_as_they_are() {
        let mut wrong = vec![];
        for text in ["send it to José", "Send the file to Sam", "delete it", "no", "ok", "find Sam", "email Sam: hola, llego tarde, tell him", "Archive", "Envoie le fichier à Sam et supprime-le", "v1", "", "🙂", "yeet it",
            "reply to Sam, danke", "play Die Toten Hosen on it", "open El Pais and read it", "no thanks", "San Francisco", "book Las Vegas hotel", "play La La Land"] {
            if read(text) != Told::English { wrong.push(format!("{text}: {}", told(text))) }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
