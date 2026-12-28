//! `javac` argument files (`javac @file`), which keep large projects under
//! the platform's command-line length limit.

use std::io;
use std::path::{Path, PathBuf};

/// Write `sources` to `path`, one double-quoted path per line.
///
/// Security: file names come from the project, and `javac` reads this file
/// with its own tokenizer. A name that ends its quotes early would have the
/// rest of it read as options, such as an annotation processor to run. A line
/// break always does that, so escaping is not enough; a double quote does it
/// when the platform charset swallows the backslash before it. Such a path is
/// an error and nothing is written: leaving the file out instead would make
/// `javac` report false errors elsewhere.
pub fn write_argfile(path: &Path, sources: &[PathBuf]) -> io::Result<()> {
    let mut content = String::new();
    for source in sources {
        let text = source
            .to_str()
            .filter(|text| !text.contains(|c: char| c.is_control() || c == '"'))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "javac cannot be given this path safely, because it contains a line \
                         break, another control character, a double quote or invalid Unicode: \
                         {source:?}. Rename the file or folder"
                    ),
                )
            })?;
        content.push('"');
        content.push_str(&text.replace('\\', "\\\\"));
        content.push_str("\"\n");
    }
    std::fs::write(path, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("jvl-argfile-{label}-{}", std::process::id()))
    }

    /// `javac` reads the file with its own small tokenizer. A line break ends
    /// a quoted path there, so whatever follows it in the name is read as
    /// more arguments. A double quote is escaped with `\`, but JDK 8 to 17
    /// decode the file with the platform charset, and in GBK or Big5 that
    /// byte can be swallowed as the second half of the character before it.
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
    #[cfg(target_os = "linux")]
    #[test]
    fn refuses_a_path_that_is_not_unicode() {
        use std::os::unix::ffi::OsStrExt;
        let source = PathBuf::from(std::ffi::OsStr::from_bytes(b"/ws/A\xff.java"));

        let err = write_argfile(&temp_file("lossy"), &[source]).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
