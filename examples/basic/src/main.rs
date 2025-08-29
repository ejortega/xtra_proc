use xtra_proc::{actor, handler};

#[actor]
struct MyActor {
    pub counter: usize,
}

#[actor]
impl MyActor {
    pub fn new(init: usize) -> Self {
        Self { counter: init }
    }

    #[handler]
    pub async fn hello_world(&mut self, s: String) -> String {
        self.counter += 1;
        let out = format!("hello {}", s);
        println!("{}", out);
        out
    }

    #[handler]
    pub async fn method_two(&mut self, _a: u32, _b: String) -> Result<String, ()> {
        Err(())
    }
}

#[tokio::main]
async fn main() {
    let actor = MyActor::start_tokio(123);
    let _ = actor.hello_world("123".into()).await;
}
