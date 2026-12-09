//! Host bindings for compiled modules.

pub trait Host {
    fn print_i32(&mut self, value: i32);
    fn print_i64(&mut self, value: i64);
    fn print_f64(&mut self, value: f64);
    fn print_bool(&mut self, value: bool);
    fn print_str(&mut self, value: &str);
    fn print_unit(&mut self);

    fn src_len(&mut self) -> i32 {
        0
    }

    fn src_byte(&mut self, _index: i32) -> i32 {
        0
    }

    fn output(&self) -> String {
        String::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct PrintHost {
    pub output: String,
    pub limit: usize,
}

impl PrintHost {
    pub fn new(limit: usize) -> Self {
        Self {
            output: String::new(),
            limit,
        }
    }

    fn line(&mut self, text: &str) {
        if self.output.len() + text.len() + 1 <= self.limit {
            self.output.push_str(text);
            self.output.push('\n');
        }
    }
}

impl Host for PrintHost {
    fn print_i32(&mut self, value: i32) {
        self.line(&value.to_string());
    }

    fn print_i64(&mut self, value: i64) {
        self.line(&value.to_string());
    }

    fn print_f64(&mut self, value: f64) {
        self.line(&value.to_string());
    }

    fn print_bool(&mut self, value: bool) {
        self.line(if value { "true" } else { "false" });
    }

    fn print_str(&mut self, value: &str) {
        self.line(value);
    }

    fn print_unit(&mut self) {
        self.line("()");
    }

    fn output(&self) -> String {
        self.output.clone()
    }
}
