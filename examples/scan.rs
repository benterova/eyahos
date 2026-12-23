//! Scans the library as the window does and lists the books, for the tests: `scan [play]`

use audiobooks::library::Library;
use audiobooks::paths::Dirs;
use audiobooks::settings::Settings;

fn main() {
    let dirs = Dirs::new();
    let mut library = Library::load(&dirs);
    let start = std::time::Instant::now();
    library.scan(&Settings::load(&dirs).roots(&dirs), |_, _| true);
    library.save(&dirs).expect("cannot save the library");
    eprintln!("{} books, {} files in {:?}", library.books.len(), library.files.len(), start.elapsed());
    for book in &library.books {
        println!("{}\t{}\t{}\t{}\t{}\t{:?}", book.id, book.title(), book.author(), book.duration, book.files.len(), book.problem);
    }
}
