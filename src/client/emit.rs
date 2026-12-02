//! Line/indent builder for the generated client program.
//!
//! Generated code is meant to be read: one statement per line, two spaces per
//! level. Building that by hand with `\` continuations and `\x20` escapes is
//! where indentation bugs came from, so multi-line sections use this instead.

pub(crate) struct Emitter {
    output: String,
    depth: usize,
}

impl Emitter {
    pub(crate) fn new() -> Self {
        Self {
            output: String::new(),
            depth: 0,
        }
    }

    /// Append one line at the current depth.
    pub(crate) fn line(&mut self, text: &str) {
        for _ in 0..self.depth {
            self.output.push_str("  ");
        }
        self.output.push_str(text);
        self.output.push('\n');
    }

    /// Write `header {` and go one level deeper.
    pub(crate) fn open(&mut self, header: &str) {
        self.line(&format!("{header} {{"));
        self.depth += 1;
    }

    /// Go one level shallower and write `}` plus `suffix`.
    ///
    /// `suffix` is `","` or `";"` when closing an object literal, empty when
    /// closing a block.
    pub(crate) fn close(&mut self, suffix: &str) {
        debug_assert!(self.depth > 0, "close() without a matching open()");
        self.depth -= 1;
        self.line(&format!("}}{suffix}"));
    }

    /// `header {` … `}` with `body` written one level deeper.
    pub(crate) fn block(&mut self, header: &str, body: impl FnOnce(&mut Self)) {
        self.open(header);
        body(self);
        self.close("");
    }

    pub(crate) fn into_string(self) -> String {
        self.output
    }
}

#[cfg(test)]
mod tests {
    use super::Emitter;

    #[test]
    fn indents_blocks_and_object_literals() {
        let mut emitter = Emitter::new();
        emitter.block("if (ready)", |emitter| {
            emitter.line("run();");
            emitter.open("options =");
            emitter.line("fast: true");
            emitter.close(";");
        });

        assert_eq!(
            emitter.into_string(),
            "if (ready) {\n  run();\n  options = {\n    fast: true\n  };\n}\n"
        );
    }
}
