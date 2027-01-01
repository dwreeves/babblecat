// DuckDB for the page: its WebAssembly build, run on the page's own thread so
// that a search answers at once, as it does in a terminal. `src/web/page.rs`
// calls these.
import * as duckdb from "./node_modules/@duckdb/duckdb-wasm/dist/duckdb-browser-blocking.mjs";

let conn = null;
// The statements prepared so far, by their text.
const prepared = new Map();

window.babblecatDuck = {
  // Fetches the site's file of that name, gzipped, while DuckDB starts, and
  // opens the word table from it.
  async open(name) {
    const fetched = (async () => {
      const answer = await fetch(new URL(name, document.baseURI));
      if (!answer.ok) throw new Error(`the site has no ${name}`);
      const plain = answer.body.pipeThrough(new DecompressionStream("gzip"));
      return new Uint8Array(await new Response(plain).arrayBuffer());
    })();
    const started = (async () => {
      const wasm = new URL("duckdb-eh.wasm", document.baseURI).href;
      const bundle = { mainModule: wasm, mainWorker: "" };
      const db = await duckdb.createDuckDB(
        { mvp: bundle, eh: bundle },
        new duckdb.VoidLogger(),
        duckdb.BROWSER_RUNTIME,
      );
      await db.instantiate();
      return db;
    })();
    const [file, db] = await Promise.all([fetched, started]);
    db.open({ path: ":memory:" });
    db.registerFileBuffer("site.duckdb", file);
    conn = db.connect();
    // The tables are copied into memory, as the terminal copies them from its cache.
    conn.query("ATTACH 'site.duckdb' AS site (READ_ONLY)");
    conn.query("CREATE TABLE memory.words AS SELECT * FROM site.words");
    conn.query("CREATE TABLE memory.effects AS SELECT * FROM site.effects");
    conn.query("CREATE TABLE memory.goals AS SELECT * FROM site.goals");
    // The rest is read once, straight from the file: see `done`.
    conn.query("USE site");
    this.db = db;
  },

  // Lets the file go once everything has been read from it.
  done() {
    conn.query("USE memory");
    conn.query("DETACH site");
    this.db.dropFile("site.duckdb");
    conn.query("CREATE TABLE partners (owner UINTEGER, id UINTEGER, fraction DOUBLE)");
  },

  // A query's numbers, row after row: every column a DOUBLE.
  numbers(sql) {
    const table = conn.query(sql);
    const columns = [];
    for (let c = 0; c < table.numCols; c++) columns.push(table.getChildAt(c).toArray());
    // Counted once: an Arrow table adds its batches up each time it is asked.
    const rows = table.numRows;
    const width = columns.length;
    const found = new Float64Array(rows * width);
    for (let c = 0; c < width; c++) {
      const column = columns[c];
      for (let row = 0; row < rows; row++) found[row * width + c] = column[row];
    }
    return found;
  },

  // A query's first column, as text.
  strings(sql) {
    const column = conn.query(sql).getChildAt(0);
    const found = new Array(column ? column.length : 0);
    for (let row = 0; row < found.length; row++) found[row] = column.get(row) ?? "";
    return found;
  },

  // The one blob a query finds; empty if it finds none.
  blob(sql) {
    const table = conn.query(sql);
    return table.numRows > 0 ? table.getChildAt(0).get(0) : new Uint8Array(0);
  },

  // Runs a search: the total, then the id of each row.
  search(sql, params) {
    let statement = prepared.get(sql);
    if (!statement) {
      if (prepared.size > 200) {
        for (const old of prepared.values()) old.close();
        prepared.clear();
      }
      statement = conn.prepare(sql);
      prepared.set(sql, statement);
    }
    const table = statement.query(...params);
    const rows = table.numRows;
    const found = new Float64Array(rows + 1);
    if (rows > 0) {
      found[0] = Number(table.getChildAt(1).get(0));
      found.set(table.getChildAt(0).toArray(), 1);
    }
    return found;
  },

  exec(sql) {
    conn.query(sql);
  },

  // The names of the columns of `words`.
  columns() {
    const table = conn.query(
      "SELECT column_name FROM information_schema.columns WHERE table_name = 'words'",
    );
    return table.getChildAt(0).toArray().map(String);
  },
};
