# Changelog

## 0.1.0

- Stage 6 §13 (书-26, D585–D587): a new kind, “Book imported from a Markdown folder”. Pick a folder you allowed and
  press Import: the folder becomes a book (named by its `README.md`'s first heading, else the folder), each subfolder
  a chapter (its `README.md` or `index.md` first), each `.md` file a page (named by its front matter's `title` or its
  first `# heading`, else the file name; `tags` and `description` kept), in the order of the numbers the names start
  with. Pictures the pages show are stored in the workspace; `[[name]]`, `[text](other.md)` and
  `[text](other.md#section)` become the book's references; links that lead nowhere stay plain text and are listed;
  other files (PDF and so on) are listed, not imported; hidden files and `.git` are skipped. “Split each file at its
  headings” takes a book exported as one file back into its chapters and pages. At most 5,000 files. The book is
  made by the book plugin from the outline (its `build`); if anything goes wrong nothing half-made is kept. The
  record says when, which book, how many pages and pictures, and what was left out; importing again makes another
  book (“(import 2)”).
