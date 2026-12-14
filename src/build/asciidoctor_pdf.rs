//! The PDFs of the build `asciidoctor`: Asciidoctor PDF, the pinned gems with
//! the Ruby they run on, converts every document the build makes a page of
//! into a PDF beside that page ([`pdf`]), under the limits of the page.
//!
//! What the script gives for each document the tool reads ([`Results`]) and
//! judges: a document the converter cannot convert, every message it logs,
//! a header that states another version than the run's where the unit selects
//! the version writer `asciidoc`, every file it reads that lies where the
//! document may not read ([`outside`]), every character it does not draw in
//! the font it is set in ([`undrawn`]), and every gem `RubyGems` activated
//! that is not part of the Ruby it ran on ([`unpinned`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::run::asciidoc::{self, Message};

/// The name the register gives Asciidoctor PDF.
pub const NAME: &str = "asciidoctor-pdf";

/// What the script is handed: the documents and the folder their PDFs go
/// to, in the folder of the work.
pub const JOB: &str = "asciidoctor-pdf.json";

/// What Asciidoctor PDF gave for each document, as the script writes it, in
/// the folder of the work.
pub const RESULTS: &str = "asciidoctor-pdf-results.json";

/// What runs Asciidoctor PDF on Ruby, through its library, for the build
/// `asciidoctor`.
///
/// Ruby starts in the repository root with the folders of the pinned gems on
/// its load path. Each document is loaded from the folder it lies in, so that
/// a path the document names for its theme or its fonts (`pdf-theme`,
/// `pdf-themesdir`, `pdf-fontsdir`) reads from there, in the safe mode `safe`
/// with that folder as the base directory, as the page is, and standalone,
/// so that it gets its title, and its title page where it asks for one. No extension is
/// registered and no option names a template, a converter or a file. Four
/// attributes are set in a way no line of the document can change:
/// `allow-uri-read` stays unset, so nothing is read from the network;
/// `source-highlighter` stays unset, so no library for it is loaded;
/// `optimize` stays unset, so no program is started to make the PDF smaller;
/// and `backend` is `pdf`, the converter of Asciidoctor PDF. The PDF of the
/// document is written as `<n>.pdf`, `n` its place in the job counted from 0,
/// into the folder the job names (`pdfs`).
///
/// It reads what it is handed (`JOB`) and where it writes what Asciidoctor PDF
/// gave (`RESULTS`) from its environment, and writes for each document why it
/// could not be converted where it could not, every message logged while it
/// was loaded and converted, whether Asciidoctor gave it a header with a title
/// (`titled`), the value of the attribute `revnumber` twice, `null` where it
/// is not set: once it was loaded (`revnumber`), which is what the title page
/// shows, drawn before the body, and once it was converted (`converted`),
/// which is what the running content of its pages shows, drawn after the
/// body; and every file opened
/// while it was loaded and converted (`opened`), in order, each with whether
/// it was opened to be written (`written`). A file is counted when Ruby opens
/// it by its path: `File.new` and `File.open`, and what goes through them,
/// such as `Kernel#open` and `Pathname#open`, and `IO.read`, `IO.binread`,
/// `IO.foreach` and `IO.readlines`, which open a file without `File.new`.
/// What Ruby loads with `require` is not counted.
///
/// It also writes every character that reached a font and was not drawn as
/// itself (`missing`), once for each font and each thing set in its place,
/// with the font's family as the theme names it, for a font from a file the
/// file, and what the converter set in its place (`instead`). It reads that
/// where the converter replaces such a character, in the PDF it writes rather
/// than in the copy it only measures with (`scratch?`), and changes nothing of
/// what is drawn; which of them pass is decided in Rust ([`undrawn`]).
///
/// A font every PDF reader carries holds only the characters of Windows-1252,
/// and the converter turns the text it hands such a font into that character
/// set: with a table of its own for a few characters, where every character
/// of the text is in the character set or in the table, and with `¬` for
/// every character outside the character set otherwise. Each character of
/// the text outside Windows-1252 is written, with `¬` in its place where the
/// text came out with more `¬` than it holds, and else with what the
/// converter gives for that character alone. Since the converter turns the
/// text into Windows-1252 before it breaks it into lines and when it measures
/// it, a character it was handed is named even where the text is then cut
/// off, such as running content longer than its line: the document holds it.
///
/// A font from a file draws the empty glyph of the font for a character it
/// has no glyph for; each character of the text as it is drawn that the font
/// has no glyph for is written, with nothing named in its place (`null`). A
/// character a fallback font of the theme holds is drawn in that font, and
/// one that none holds is drawn, and named, in the font it is set in; the
/// converter turns to no fallback font for a font every PDF reader carries.
///
/// Before it loads anything, it limits `RubyGems` to that Ruby's own gem
/// folder, the folder `gems/<ruby_version>` below its `rubylibprefix`, beside
/// its own library (`Gem.use_paths`): `RubyGems` always knows the default
/// gems besides, and a gem in the user's folder or in the folder a
/// distribution gives to `gem install` is not found. Ruby starts without the
/// features it would otherwise activate as gems before the script runs
/// ([`DISABLED`]), so nothing has been activated from elsewhere by then.
///
/// Once every document is converted, it writes every gem `RubyGems` activated
/// (`activated`), each with its name, its version and the file of its
/// specification as `RubyGems` names it (`specification`): the pinned gems
/// are found on the load path and are never among them. And it writes what
/// [`unpinned`] needs of that Ruby (`ruby`): its version, its folder of
/// default specifications as `RubyGems` reads it, its own gem folder, where a
/// Ruby without a distribution's patch installs further gems as well, every
/// specification in that folder with its name and version, both `null` where
/// it cannot be read (`in_gem_folder`), and the list `RubyGems` keeps of the
/// gems that became bundled, each with the version of Ruby in which it became
/// bundled (`Gem::BUNDLED_GEMS::SINCE`), or `null` for a Ruby that keeps no
/// such list, as one before 3.3 does (`became_bundled`).
pub const ASCIIDOCTOR_PDF: &str = r##"
gem_folder = File.join(RbConfig::CONFIG["rubylibprefix"], "gems", RbConfig::CONFIG["ruby_version"])
Gem.use_paths(gem_folder, [gem_folder])
require "json"

job = JSON.parse(File.read(ENV.fetch("JOB"), encoding: "UTF-8"))
require "asciidoctor/pdf"

module Opened
  WRITING = File::WRONLY | File::RDWR | File::CREAT

  class << self
    attr_accessor :files

    def note(path, mode, flags)
      return if files.nil? || !(path.is_a?(String) || path.respond_to?(:to_path))
      written = case mode
                when Integer then mode & WRITING != 0
                when String then mode.start_with?("w", "a")
                else false
                end
      written ||= flags.is_a?(Integer) && flags & WRITING != 0
      path = path.respond_to?(:to_path) ? path.to_path : path
      files << { "path" => File.expand_path(path), "written" => written }
    end
  end
end

File.prepend(Module.new do
  def initialize(path = nil, mode = nil, *rest, **options, &block)
    Opened.note(path, options.fetch(:mode, mode), options[:flags])
    super
  end
end)
IO.singleton_class.prepend(Module.new do
  %i[read binread foreach readlines].each do |name|
    define_method(name) do |path, *rest, **options, &block|
      Opened.note(path, nil, nil)
      super(path, *rest, **options, &block)
    end
  end
end)

module Missing
  NOT_SIGN = "\u00ac".encode("windows-1252")

  class << self
    attr_accessor :characters

    def note(character, font, file, instead)
      return if characters.nil?
      characters[[character, font, file, instead]] ||= {
        "character" => character,
        "font" => font,
        "file" => file,
        "instead" => instead,
      }
    end

    def windows_1252?(character)
      character.encode("windows-1252")
      true
    rescue EncodingError
      false
    end
  end
end

Prawn::Fonts::AFM.prepend(Module.new do
  def normalize_encoding(text)
    encoded = super
    if !@document.scratch? && text.encoding == Encoding::UTF_8 && !text.ascii_only?
      marked = encoded.count(Missing::NOT_SIGN) > text.count("\u00ac")
      text.each_char.uniq.each do |char|
        next if Missing.windows_1252?(char)
        instead = marked ? Missing::NOT_SIGN : super(char)
        Missing.note(char, family.to_s, nil, instead.encode("UTF-8"))
      end
    end
    encoded
  end
end)
Prawn::Fonts::TTF.prepend(Module.new do
  def encode_text(text, options = {})
    unless @document.scratch?
      text.chomp.each_char.uniq.each do |char|
        Missing.note(char, family.to_s, name, nil) unless glyph_present?(char)
      end
    end
    super
  end
end)

documents = job.fetch("files").each_with_index.map do |file, index|
  logger = Asciidoctor::MemoryLogger.new
  Asciidoctor::LoggerManager.logger = logger
  path = File.expand_path(file)
  folder = File.dirname(path)
  failed = nil
  titled = false
  revnumber = nil
  converted = nil
  Opened.files = []
  Missing.characters = {}
  begin
    Dir.chdir(folder) do
      doc = Asciidoctor.load_file(
        path,
        safe: :safe,
        base_dir: folder,
        standalone: true,
        sourcemap: true,
        attributes: {
          "allow-uri-read" => nil,
          "source-highlighter" => nil,
          "optimize" => nil,
          "backend" => "pdf",
        },
      )
      titled = doc.header?
      revnumber = doc.attr("revnumber")
      pdf = doc.convert
      converted = doc.attr("revnumber")
      doc.write(pdf, File.join(job.fetch("pdfs"), "#{index}.pdf"))
    end
  rescue StandardError, ScriptError => error
    failed = error.message
  end
  opened = Opened.files
  Opened.files = nil
  missing = Missing.characters.values
  Missing.characters = nil
  messages = logger.messages.map do |message|
    text = message[:message]
    location = text.is_a?(Hash) ? text[:source_location] : nil
    {
      "severity" => message[:severity].to_s,
      "text" => text.is_a?(Hash) ? text[:text].to_s : text.to_s,
      "file" => location&.file,
      "line" => location&.lineno,
    }
  end
  {
    "file" => file,
    "failed" => failed,
    "messages" => messages,
    "titled" => titled,
    "revnumber" => revnumber,
    "converted" => converted,
    "opened" => opened,
    "missing" => missing,
  }
end
activated = Gem.loaded_specs.values.map do |spec|
  { "name" => spec.name, "version" => spec.version.to_s, "specification" => spec.loaded_from.to_s }
end
in_gem_folder = Dir.glob(File.join(gem_folder, "specifications", "*.gemspec")).sort.map do |file|
  name = version = nil
  begin
    stub = Gem::StubSpecification.gemspec_stub(file, gem_folder, File.join(gem_folder, "gems"))
    name = stub.name&.to_s
    version = stub.version&.to_s
  rescue StandardError, ScriptError
    name = version = nil
  end
  name = version = nil if name.nil? || version.nil?
  { "specification" => file, "name" => name, "version" => version }
end
ruby = {
  "version" => RUBY_VERSION,
  "default_specifications" => Gem.default_specifications_dir,
  "gem_folder" => gem_folder,
  "in_gem_folder" => in_gem_folder,
  "became_bundled" => defined?(Gem::BUNDLED_GEMS::SINCE) ? Gem::BUNDLED_GEMS::SINCE : nil,
}
File.write(
  ENV.fetch("RESULTS"),
  JSON.generate({ "documents" => documents, "activated" => activated, "ruby" => ruby }),
)
"##;

/// The variables Ruby does not inherit: they would make it load more, or
/// steer where `RubyGems` looks for the gems it activates. `RUBYOPT` and
/// `RUBYLIB` add options and folders to load from; `GEM_HOME`, `GEM_PATH` and
/// `GEM_SPEC_CACHE` name further folders of gems and of their descriptions;
/// `RUBYGEMS_GEMDEPS` names a file of gems to activate at start. Without them
/// `RubyGems` still finds the gems bundled with Ruby, in Ruby's own folder,
/// to which the script then limits it.
pub const REMOVED: &[&str] = &[
    "RUBYOPT",
    "RUBYLIB",
    "GEM_HOME",
    "GEM_PATH",
    "GEM_SPEC_CACHE",
    "RUBYGEMS_GEMDEPS",
];

/// The features Ruby starts without: `did_you_mean`, `error_highlight` and
/// `syntax_suggest` would otherwise be activated as gems before the script
/// runs, the newest version `RubyGems` finds, in the user's folder as well,
/// before the script can limit it to Ruby's own gems. Without them nothing is
/// activated before the script.
pub const DISABLED: &str = "--disable=did_you_mean,error_highlight,syntax_suggest";

/// A command that starts Ruby, `ruby`, without the features of [`DISABLED`],
/// with the folders of `load_path` in front of its load path, hands it
/// [`ASCIIDOCTOR_PDF`], and the job and the results in `folder`, without the
/// variables of [`REMOVED`].
pub fn started(command: &mut Command, load_path: &[PathBuf], folder: &Path) {
    command.arg(DISABLED);
    for path in load_path {
        command.arg("-I").arg(path);
    }
    for name in REMOVED {
        command.env_remove(name);
    }
    command
        .args(["-e", ASCIIDOCTOR_PDF])
        .env("JOB", folder.join(JOB))
        .env("RESULTS", folder.join(RESULTS));
}

/// What [`ASCIIDOCTOR_PDF`] wrote, read.
///
/// # Errors
///
/// Returns why it does not read, as a sentence for the log.
pub fn read(text: &str) -> Result<Results, String> {
    serde_json::from_str(text)
        .map_err(|error| format!("what Asciidoctor PDF gave does not read: {error}"))
}

/// What the script writes: what Asciidoctor PDF gave for each document, in
/// the order of the job.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    /// One entry for each document.
    pub documents: Vec<Converted>,
    /// Every gem `RubyGems` activated while the documents were converted.
    pub activated: Vec<Activated>,
    /// What [`unpinned`] needs of the Ruby the converter ran on.
    pub ruby: Ruby,
}

/// One gem `RubyGems` activated.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activated {
    /// Its name.
    pub name: String,
    /// Its version.
    pub version: String,
    /// The file of its specification, as `RubyGems` names it.
    pub specification: String,
}

/// The Ruby the converter ran on, as far as [`unpinned`] judges by it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ruby {
    /// Its version, `RUBY_VERSION`.
    pub version: String,
    /// Its folder of default specifications, as `RubyGems` reads it.
    pub default_specifications: String,
    /// Its own gem folder, `gems/<ruby_version>` below its `rubylibprefix`.
    pub gem_folder: String,
    /// Every specification in that folder.
    pub in_gem_folder: Vec<Gem>,
    /// The list `RubyGems` keeps of the gems that became bundled
    /// (`Gem::BUNDLED_GEMS::SINCE`), each name with the version of Ruby in
    /// which it became bundled, or [`None`] where it keeps none. It holds no
    /// gem that was bundled from the start, and a newer Ruby drops the older
    /// entries.
    pub became_bundled: Option<BTreeMap<String, String>>,
}

/// A specification in the gem folder of a Ruby.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gem {
    /// The file of the specification.
    pub specification: String,
    /// The name of its gem, or [`None`] where it cannot be read.
    pub name: Option<String>,
    /// The version of its gem, or [`None`] where it cannot be read.
    pub version: Option<String>,
}

/// What Asciidoctor PDF gave for one document.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Converted {
    /// The document, as a path from the repository root.
    pub file: String,
    /// Why it could not be loaded or converted, where it could not.
    pub failed: Option<String>,
    /// Every message logged while it was loaded and converted.
    pub messages: Vec<Message>,
    /// Whether Asciidoctor gave it a header with a title once it was loaded.
    pub titled: bool,
    /// The value of the attribute `revnumber` once it was loaded, as its
    /// header left it: the version the title page of its PDF shows. [`None`]
    /// where it is not set.
    pub revnumber: Option<String>,
    /// The value of the attribute `revnumber` once it was converted, after
    /// its body: the version the running content of its PDF shows. [`None`]
    /// where it is not set.
    pub converted: Option<String>,
    /// Every file opened while it was loaded and converted, in order.
    pub opened: Vec<Opened>,
    /// Every character the converter could not draw in the font it set it
    /// in, once for each font, in the order it met them.
    pub missing: Vec<Missing>,
}

impl Converted {
    /// The document as the check `asciidoc` and the page describe one, with
    /// its messages and its header, so that it is judged by the same rules:
    /// why it could not be converted is not carried over, since the PDF says
    /// that in its own words ([`failed`]).
    #[must_use]
    pub fn as_document(&self) -> asciidoc::Document {
        asciidoc::Document {
            file: self.file.clone(),
            includes: Vec::new(),
            failed: None,
            messages: self.messages.clone(),
            asks: Vec::new(),
            titled: self.titled,
            revnumber: self.revnumber.clone(),
            converted: self.converted.clone(),
        }
    }
}

/// One file the converter opened.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opened {
    /// The file, as an absolute path.
    pub path: String,
    /// Whether it was opened to be written: the PDF itself, or a file the
    /// converter writes for itself, such as an image embedded in the document
    /// as data, which it reads again afterwards.
    pub written: bool,
}

/// One character that reached a font and was not drawn as itself.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Missing {
    /// The character.
    pub character: String,
    /// The family of the font, as the theme names it.
    pub font: String,
    /// The file of the font, as an absolute path, or [`None`] for a font
    /// every PDF reader carries.
    pub file: Option<String>,
    /// What the converter set in its place, empty where it left it out, or
    /// [`None`] where the font draws its empty glyph.
    pub instead: Option<String>,
}

/// The PDF of a document at this path, as a path in the site: beside its
/// page, `page`, named as the document with `.pdf` in place of its
/// extension, or behind it where it has none. The one document of a unit
/// becomes `index.html` and `<name>.pdf`.
#[must_use]
pub fn pdf(document: &str, page: &str) -> String {
    let name = document.rsplit('/').next().unwrap_or(document);
    let stem = asciidoc::without_extension(name);
    match page.rfind('/') {
        Some(slash) => format!("{}/{stem}.pdf", &page[..slash]),
        None => format!("{stem}.pdf"),
    }
}

/// The documents Asciidoctor PDF could not convert, each with the finding at
/// it, a path below `root` in it written from the root.
#[must_use]
pub fn failed<'c>(converted: &'c [Converted], root: &Path) -> Vec<(&'c str, String)> {
    let prefix = format!("{}{}", root.display(), std::path::MAIN_SEPARATOR);
    converted
        .iter()
        .filter_map(|document| {
            document.failed.as_ref().map(|reason| {
                (
                    document.file.as_str(),
                    format!(
                        "Asciidoctor PDF cannot convert it: {}",
                        reason.replace(&prefix, "")
                    ),
                )
            })
        })
        .collect()
}

/// The files Asciidoctor PDF read for a document that lie where the document
/// may not read, each once per document, with the finding at the document.
///
/// A document may read below its own folder, as safe mode lets it, and the
/// converter may read what it carries, the pinned copy in `carried`: its
/// themes, its fonts and the fonts of the libraries it is built on. A file
/// the converter wrote earlier for the same document is its own. Every other
/// file it read, such as a theme, a font or an image above the folder of the
/// document, or a file a symbolic link there leads to elsewhere, is a finding:
/// each path is compared once every link in it is followed. A path below
/// `root` is named from the root.
#[must_use]
pub fn outside<'c>(
    converted: &'c [Converted],
    root: &Path,
    carried: &Path,
) -> Vec<(&'c str, String)> {
    let carried = real(carried);
    let mut found = Vec::new();
    for document in converted {
        let folder = real(
            crate::setup::find::below(root, &document.file)
                .parent()
                .unwrap_or(root),
        );
        let mut written: BTreeSet<&str> = BTreeSet::new();
        let mut named: BTreeSet<PathBuf> = BTreeSet::new();
        for opened in &document.opened {
            if opened.written {
                written.insert(&opened.path);
                continue;
            }
            if written.contains(opened.path.as_str()) {
                continue;
            }
            let read = real(Path::new(&opened.path));
            if read.starts_with(&folder)
                || read.starts_with(&carried)
                || !named.insert(read.clone())
            {
                continue;
            }
            let shown = read.strip_prefix(root).unwrap_or(&read).display();
            found.push((
                document.file.as_str(),
                format!(
                    "Asciidoctor PDF reads {shown} for it, which lies outside the folder of the \
                     document: a PDF is built from what lies below that folder, where safe mode \
                     lets the document read, and from what the converter carries, so keep the \
                     theme, its fonts and the images beside the document."
                ),
            ));
        }
    }
    found
}

/// Every character Asciidoctor PDF did not draw for a document, each with the
/// finding at the document, which names the character, the font it is set in
/// and, for a font from a file, the file: a path below `root` named from the
/// root, and one in the pinned copy `carried` from there.
///
/// A character counts as drawn when the PDF shows that character, and else
/// only when it shows nothing or is a space and the converter left it out or
/// set nothing visible in its place ([`passes`]): so the thin spaces
/// Asciidoctor sets around a dash pass in a font every PDF reader carries,
/// where the converter sets plain spaces, and a marker of a nested list it
/// sets as another visible character does not. Where a font has no glyph for
/// a character, a font every PDF reader carries draws another character in
/// its place and a font from a file its empty glyph, and the converter says
/// nothing of either.
#[must_use]
pub fn undrawn<'c>(
    converted: &'c [Converted],
    root: &Path,
    carried: &Path,
) -> Vec<(&'c str, String)> {
    let carried = real(carried);
    converted
        .iter()
        .flat_map(|document| {
            document
                .missing
                .iter()
                .filter(|missing| !passes(missing))
                .map(|missing| (document.file.as_str(), not_drawn(missing, root, &carried)))
        })
        .collect()
}

/// Whether a character the converter did not draw as itself counts as drawn:
/// one that shows nothing or is a space, such as the zero-width space, the
/// invisible separator or the thin and the narrow space, in whose place the
/// converter set nothing or only what shows nothing or is a space.
#[must_use]
pub fn passes(missing: &Missing) -> bool {
    missing.instead.as_deref().is_some_and(|instead| {
        !missing.character.is_empty()
            && missing.character.chars().all(blank)
            && instead.chars().all(blank)
    })
}

/// Whether a character shows nothing or is a space: white space, the soft
/// hyphen, the zero-width characters and joiners, the invisible operators and
/// the byte order mark.
fn blank(character: char) -> bool {
    character.is_whitespace()
        || matches!(
            character,
            '\u{00AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'
        )
}

/// Whether a character does not show on its own: a control character, one
/// that shows nothing or is a space, or a combining mark, which sits on the
/// character before it.
fn unseen(character: char) -> bool {
    character.is_control()
        || blank(character)
        || matches!(
            character,
            '\u{0300}'..='\u{036F}'
                | '\u{1AB0}'..='\u{1AFF}'
                | '\u{1DC0}'..='\u{1DFF}'
                | '\u{20D0}'..='\u{20FF}'
                | '\u{FE20}'..='\u{FE2F}'
        )
}

/// The finding at a character the converter did not draw.
fn not_drawn(missing: &Missing, root: &Path, carried: &Path) -> String {
    let character = named(&missing.character);
    let font = &missing.font;
    let Some(file) = &missing.file else {
        let shown = if missing.instead.as_deref().is_some_and(str::is_empty) {
            "nothing"
        } else {
            "another character"
        };
        return format!(
            "Asciidoctor PDF cannot draw {character} in {font}, the font it is set in, so its PDF \
             would show {shown} in its place: the fonts every PDF reader carries, Helvetica, \
             Times-Roman and Courier, hold only the characters of Windows-1252. Set it in a font \
             that holds it, from a font file tracked in the repository that the theme names, or, \
             for a marker of a list, name one in the theme that the font holds."
        );
    };
    let file = real(Path::new(file));
    let file = if let Ok(below) = file.strip_prefix(root) {
        below.display().to_string()
    } else if let Ok(below) = file.strip_prefix(carried) {
        format!("{} among the pinned gems", below.display())
    } else {
        file.display().to_string()
    };
    format!(
        "Asciidoctor PDF cannot draw {character} in {font}, the font it is set in, from {file}, \
         which has no glyph for it, so its PDF would show a box or nothing in its place. Set it \
         in a font that holds it, from a font file tracked in the repository that the theme \
         names, or name a fallback font that holds it in the theme (`font-fallbacks`)."
    )
}

/// A character as a finding names it: itself and its code point, or its code
/// point alone where it does not show on its own ([`unseen`]).
fn named(character: &str) -> String {
    let points: Vec<String> = character
        .chars()
        .map(|char| format!("U+{:04X}", u32::from(char)))
        .collect();
    let points = points.join(" ");
    if character.chars().any(unseen) {
        points
    } else {
        format!("{character} ({points})")
    }
}

/// Every gem `RubyGems` activated that is not part of the Ruby the converter
/// ran on, and every specification in that Ruby's own gem folder that cannot
/// be read, each with the finding, which names the gem, its version and the
/// file of its specification, or the file that cannot be read. The pinned
/// gems are found on the load path and are never activated, and the script
/// limits `RubyGems` to that Ruby's own gem folder beside its default gems;
/// a Ruby without a distribution's patch installs further gems into that very
/// folder, so every gem activated is judged.
///
/// A default gem is part of the runtime when its specification lies in that
/// Ruby's folder of default specifications, which holds exactly the versions
/// it ships and nothing installed later. A bundled gem is part of the runtime
/// when all three hold: its specification lies in that Ruby's own gem folder;
/// its name is on the list of gems that became bundled, from a version of
/// Ruby no later than its own; and it is the only version of that name in
/// that folder, since nothing there records which version the Ruby shipped.
/// The file of a specification is taken as `RubyGems` names it, and only the
/// folder it lies in is compared once every link in it is followed: a link
/// to a default specification from another folder does not make its gem a
/// default gem, since `RubyGems` loads the gem's code from beside the link.
#[must_use]
pub fn unpinned(results: &Results) -> Vec<String> {
    let ruby = &results.ruby;
    let defaults = real(Path::new(&ruby.default_specifications));
    let own = real(&Path::new(&ruby.gem_folder).join("specifications"));
    let mut found: Vec<String> = results
        .activated
        .iter()
        .filter_map(|gem| {
            let folder = Path::new(&gem.specification).parent().map(real);
            if folder.as_ref() == Some(&defaults) {
                return None;
            }
            let (why, advice) = if folder.as_ref() != Some(&own) {
                (
                    "which lies outside the folders of Ruby's own gems".to_owned(),
                    "Build with a Ruby that has only its own gems.".to_owned(),
                )
            } else if !became_bundled(ruby, &gem.name) {
                (
                    format!(
                        "which lies in the gem folder of Ruby {} but is not on the list of gems \
                         that became bundled (Gem::BUNDLED_GEMS::SINCE), so the tool cannot take \
                         it for Ruby's own",
                        ruby.version
                    ),
                    "Build with a Ruby that has only its own gems, or remove the gem from the \
                     gem folder of this Ruby."
                        .to_owned(),
                )
            } else {
                let versions: Vec<&str> = ruby
                    .in_gem_folder
                    .iter()
                    .filter(|other| other.name.as_deref() == Some(gem.name.as_str()))
                    .filter_map(|other| other.version.as_deref())
                    .collect();
                if versions == [gem.version.as_str()] {
                    return None;
                }
                (
                    format!(
                        "which is one of {} versions of it in the gem folder of Ruby {} ({}), \
                         where Ruby ships one, so the tool cannot tell which of them Ruby shipped",
                        versions.len(),
                        ruby.version,
                        versions.join(", ")
                    ),
                    format!(
                        "Leave only the version of {} that this Ruby shipped in its gem folder, \
                         or build with a Ruby that has only its own gems.",
                        gem.name
                    ),
                )
            };
            Some(format!(
                "Asciidoctor PDF loaded the gem {} {} from {}, {why}: a PDF is built only from \
                 the gems the register pins and from what Ruby itself carries. {advice}",
                gem.name, gem.version, gem.specification
            ))
        })
        .collect();
    found.extend(
        ruby.in_gem_folder
            .iter()
            .filter(|gem| gem.name.is_none() || gem.version.is_none())
            .map(|gem| {
                format!(
                    "The specification {} in the gem folder of Ruby {} cannot be read, so the \
                     tool cannot tell which gems that folder holds: a PDF is built only from \
                     the gems the register pins and from what Ruby itself carries. Repair or \
                     remove that file, or build with a Ruby that has only its own gems.",
                    gem.specification, ruby.version
                )
            }),
    );
    found
}

/// Whether a gem of this name is on a Ruby's list of gems that became
/// bundled, from a version of Ruby no later than its own.
fn became_bundled(ruby: &Ruby, name: &str) -> bool {
    ruby.became_bundled
        .as_ref()
        .and_then(|list| list.get(name))
        .is_some_and(|since| crate::programs::at_least(&ruby.version, since))
}

/// A path with every link in it followed, or the path as it is where it
/// does not lead to a file.
fn real(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}
