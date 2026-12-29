//! Paths from the project as arguments of `javac` and `java`.
//!
//! Spawning with an argument list keeps the shell out, but the tools parse
//! the list themselves: a word that starts with `-` is an option, one that
//! starts with `@` is replaced by the words in that file (an argument file),
//! and such a file has quoting rules of its own.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// Write `sources` to the argument file `path`, one double-quoted path per
/// line. This keeps large projects under the platform's command-line limit.
///
/// Security: file names come from the project. A name that ends its quotes
/// early would have the rest of it read as options, such as an annotation
/// processor to run. A line break always does that, so escaping is not
/// enough; a double quote does it when the platform charset swallows the
/// backslash before it. Quotes do not help a path that starts with `-`
/// either. Such a path is an error and nothing is written: leaving the file
/// out instead would make `javac` report false errors elsewhere.
pub fn write_argfile(path: &Path, sources: &[PathBuf]) -> io::Result<()> {
    let mut content = String::new();
    for source in sources {
        let text = source
            .to_str()
            .filter(|text| !text.is_empty() && !text.starts_with(['-', '@']))
            .filter(|text| !text.contains(|c: char| c.is_control() || c == '"'))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "javac cannot be given this path safely, because it is empty, starts \
                         with - or @, or contains a line break, another control character, a \
                         double quote or invalid Unicode: {source:?}. Rename the file or folder"
                    ),
                )
            })?;
        content.push('"');
        content.push_str(&text.replace('\\', "\\\\"));
        content.push_str("\"\n");
    }
    std::fs::write(path, content)
}

/// Join `entries` into the one argument that follows `-cp` or `-sourcepath`.
///
/// An entry that cannot be part of it is an error that names the entry.
/// Leaving it out would report every type in it as missing.
///
/// Security: `-cp` does not protect its value. A list that starts with `@` is
/// read as an argument file, one that starts with `-J` as an option of the JVM
/// that runs `javac`. Both are refused.
pub fn join_class_path(entries: &[PathBuf]) -> Result<OsString, String> {
    let joined = std::env::join_paths(entries).map_err(|err| {
        let culprit = entries.iter().find(|e| std::env::join_paths([e]).is_err());
        match culprit {
            Some(entry) => format!("{err}: {entry:?}"),
            None => err.to_string(),
        }
    })?;
    if let Some(b'@' | b'-') = joined.as_encoded_bytes().first() {
        return Err(format!(
            "a list that starts with @ or - would be read as an option: {:?}. \
             Use an absolute path",
            entries[0]
        ));
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("jvl-argfile-{label}-{}", std::process::id()))
    }

    /// `javac` reads the file with its own small tokenizer. A line break ends
    /// a quoted path there, so whatever follows it in the name is read as
    /// more arguments. A double quote is escaped with `\`, but JDK 8 and 12
    /// to 17 decode the file with the platform charset, and in GBK or Big5
    /// that byte can be swallowed as the second half of the character before
    /// it.
    #[test]
    fn refuses_a_path_that_could_end_its_quotes_early() {
        for name in [
            "A.java\n-proc:only\n-processorpath\n.\n-processor\nEvil\n-Ax=.java",
            "A.java\r-proc:only\r-Ax=.java",
            "A\u{4e2d}\" -proc:only \"-Ax=.java",
            "A\u{1b}.java",
        ] {
            let out = temp_file("refuse");
            std::fs::remove_file(&out).ok();
            let sources = [PathBuf::from("/ws/Good.java"), Path::new("/ws").join(name)];

            let err = write_argfile(&out, &sources).expect_err(name);

            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            let message = err.to_string();
            assert!(message.contains("/ws/A"), "names the file: {message}");
            assert!(
                !message.contains(char::is_control),
                "the message itself must stay on one line: {message:?}"
            );
            assert!(!out.exists(), "nothing may be written for {name:?}");
        }
    }

    /// The quotes only group characters. `javac` removes them and then reads
    /// the word like any other argument.
    #[test]
    fn refuses_a_path_that_reads_as_an_option() {
        for name in ["-Xplugin:Evil/A.java", "@options.java", ""] {
            let out = temp_file("option");
            std::fs::remove_file(&out).ok();

            let err = write_argfile(&out, &[PathBuf::from(name)]).expect_err(name);

            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
            let message = err.to_string();
            assert!(message.contains(&format!("{name:?}")), "{message}");
            assert!(!out.exists(), "nothing may be written for {name:?}");
        }
    }

    /// The format in the `javac` manual: whole name in double quotes, each
    /// backslash doubled. Every other character stands for itself.
    #[test]
    fn writes_every_other_path_as_one_quoted_line() {
        let out = temp_file("write");
        let sources = [
            PathBuf::from(r"C:\Program Files\app\Main.java"),
            PathBuf::from("/ws/it's #1 @home/\u{4e2d}\u{e9}/A,B;$C.java"),
        ];

        write_argfile(&out, &sources).unwrap();

        let written = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_file(&out).ok();
        assert_eq!(
            written,
            "\"C:\\\\Program Files\\\\app\\\\Main.java\"\n\
             \"/ws/it's #1 @home/\u{4e2d}\u{e9}/A,B;$C.java\"\n"
        );
    }

    /// A path Rust can only render lossily would name a different file.
    #[cfg(unix)]
    #[test]
    fn refuses_a_path_that_is_not_unicode() {
        use std::os::unix::ffi::OsStrExt;
        let out = temp_file("lossy");
        std::fs::remove_file(&out).ok();
        let source = PathBuf::from(std::ffi::OsStr::from_bytes(b"/ws/A\xff.java"));

        let err = write_argfile(&out, &[source]).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(!out.exists());
    }

    /// `java` and `javac` replace an argument that starts with `@` by the
    /// words in that file, and `javac` forwards `-J` to its JVM, also right
    /// after `-cp` or `-sourcepath`.
    #[test]
    fn a_class_path_is_never_an_argument_file() {
        let jar = PathBuf::from("/deps/a.jar");

        for entry in [
            "@evil/classes",
            "-J-javaagent:x.jar",
            "-J--patch-module=java.base=x",
            "-foo",
        ] {
            let relative = PathBuf::from(entry);
            let err = join_class_path(&[relative.clone(), jar.clone()]).unwrap_err();
            assert!(err.contains(entry), "names the entry: {err}");

            // Further along, an entry without the platform path separator is an ordinary folder.
            if std::env::join_paths([&relative]).is_ok() {
                let entries = [jar.clone(), relative];
                assert_eq!(
                    join_class_path(&entries).unwrap(),
                    std::env::join_paths(&entries).unwrap()
                );
            }
        }
    }

    /// Leaving such an entry out would report every type in it as missing.
    #[test]
    fn a_class_path_entry_that_cannot_be_joined_is_named() {
        let entry = if cfg!(windows) {
            "C:\\deps\\odd\"name.jar"
        } else {
            "/deps/odd:name.jar"
        };

        let err = join_class_path(&["fine.jar".into(), entry.into()]).unwrap_err();

        assert!(err.contains(&format!("{entry:?}")), "{err}");
    }
}
