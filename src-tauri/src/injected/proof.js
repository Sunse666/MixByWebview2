  // One-use proof that a command comes from this injected script.
  //
  // Tauri reaches the backend through `window.fetch`, which a page may wrap, so anything
  // this script sends can be read by the page it runs in. A long-lived token is worthless
  // there: a page that has seen one request can replay it for anything. What is sent instead
  // is a signature over the request itself, made with a secret that stays in this closure:
  // a per-run key, a random `doc` per document, and a counter that only goes up. A page can
  // read a proof, but it belongs to a request that has already been made and to arguments it
  // cannot change, and `gesture.rs` refuses a `seq` it has seen.
  //
  // `__mixSecretHex` is defined by the wrapper this file is pasted into. The message
  // format is `gesture::message` on the Rust side; `scripts/check-proof.mjs` pins the two
  // to the same answer.
  var __mixBytes = function (text) {
    if (typeof TextEncoder === "function") return new TextEncoder().encode(text);
    var raw = unescape(encodeURIComponent(text));
    var out = new Uint8Array(raw.length);
    for (var index = 0; index < raw.length; index += 1) out[index] = raw.charCodeAt(index);
    return out;
  };

  var __mixHex = function (bytes) {
    var out = "";
    for (var index = 0; index < bytes.length; index += 1) {
      out += (bytes[index] < 16 ? "0" : "") + bytes[index].toString(16);
    }
    return out;
  };

  // SHA-256 (FIPS 180-4). `crypto.subtle` would be the obvious choice, but it is absent
  // on an insecure origin, and a shortcut has to work on an http page as well.
  var __mixSha256 = (function () {
    var K = [
      0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
      0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
      0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
      0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
      0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
      0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
      0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
      0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    var W = new Int32Array(64);
    return function (input) {
      var length = input.length;
      var blocks = ((length + 9 + 63) >> 6) << 6;
      var data = new Uint8Array(blocks);
      data.set(input);
      data[length] = 0x80;
      // The bit length as a 64-bit big-endian number. A message here is far below 512 MB,
      // so the high half is zero and the low half fits in a double.
      var bits = length * 8;
      data[blocks - 4] = (bits >>> 24) & 255;
      data[blocks - 3] = (bits >>> 16) & 255;
      data[blocks - 2] = (bits >>> 8) & 255;
      data[blocks - 1] = bits & 255;
      var h0 = 0x6a09e667;
      var h1 = 0xbb67ae85;
      var h2 = 0x3c6ef372;
      var h3 = 0xa54ff53a;
      var h4 = 0x510e527f;
      var h5 = 0x9b05688c;
      var h6 = 0x1f83d9ab;
      var h7 = 0x5be0cd19;
      for (var offset = 0; offset < blocks; offset += 64) {
        for (var index = 0; index < 16; index += 1) {
          var at = offset + index * 4;
          W[index] =
            (data[at] << 24) | (data[at + 1] << 16) | (data[at + 2] << 8) | data[at + 3];
        }
        for (index = 16; index < 64; index += 1) {
          var x = W[index - 15];
          var y = W[index - 2];
          var s0 = ((x >>> 7) | (x << 25)) ^ ((x >>> 18) | (x << 14)) ^ (x >>> 3);
          var s1 = ((y >>> 17) | (y << 15)) ^ ((y >>> 19) | (y << 13)) ^ (y >>> 10);
          W[index] = (W[index - 16] + s0 + W[index - 7] + s1) | 0;
        }
        var a = h0;
        var b = h1;
        var c = h2;
        var d = h3;
        var e = h4;
        var f = h5;
        var g = h6;
        var h = h7;
        for (index = 0; index < 64; index += 1) {
          var S1 = ((e >>> 6) | (e << 26)) ^ ((e >>> 11) | (e << 21)) ^ ((e >>> 25) | (e << 7));
          var ch = (e & f) ^ (~e & g);
          var t1 = (h + S1 + ch + K[index] + W[index]) | 0;
          var S0 = ((a >>> 2) | (a << 30)) ^ ((a >>> 13) | (a << 19)) ^ ((a >>> 22) | (a << 10));
          var maj = (a & b) ^ (a & c) ^ (b & c);
          var t2 = (S0 + maj) | 0;
          h = g;
          g = f;
          f = e;
          e = (d + t1) | 0;
          d = c;
          c = b;
          b = a;
          a = (t1 + t2) | 0;
        }
        h0 = (h0 + a) | 0;
        h1 = (h1 + b) | 0;
        h2 = (h2 + c) | 0;
        h3 = (h3 + d) | 0;
        h4 = (h4 + e) | 0;
        h5 = (h5 + f) | 0;
        h6 = (h6 + g) | 0;
        h7 = (h7 + h) | 0;
      }
      var words = [h0, h1, h2, h3, h4, h5, h6, h7];
      var out = new Uint8Array(32);
      for (var word = 0; word < 8; word += 1) {
        out[word * 4] = (words[word] >>> 24) & 255;
        out[word * 4 + 1] = (words[word] >>> 16) & 255;
        out[word * 4 + 2] = (words[word] >>> 8) & 255;
        out[word * 4 + 3] = words[word] & 255;
      }
      return out;
    };
  })();

  // HMAC-SHA256 (RFC 2104).
  var __mixHmac = function (key, text) {
    var block = 64;
    var short = key.length > block ? __mixSha256(key) : key;
    var inner = new Uint8Array(block + text.length);
    var outer = new Uint8Array(block + 32);
    for (var index = 0; index < block; index += 1) {
      var byte = index < short.length ? short[index] : 0;
      inner[index] = byte ^ 0x36;
      outer[index] = byte ^ 0x5c;
    }
    inner.set(text, block);
    outer.set(__mixSha256(inner), block);
    return __mixSha256(outer);
  };

  var __mixUnhex = function (text) {
    var out = new Uint8Array(text.length / 2);
    for (var index = 0; index < out.length; index += 1) {
      out[index] = parseInt(text.substr(index * 2, 2), 16);
    }
    return out;
  };

  var __mixSecret =
    typeof __mixSecretHex === "string" ? __mixUnhex(__mixSecretHex) : new Uint8Array(0);

  var __mixDoc = (function () {
    var bytes = new Uint8Array(16);
    try {
      window.crypto.getRandomValues(bytes);
    } catch (error) {
      for (var index = 0; index < 16; index += 1) bytes[index] = Math.floor(Math.random() * 256);
    }
    return __mixHex(bytes);
  })();

  var __mixSeq = 0;

  var __mixMessage = function (doc, seq, command, bind) {
    return "mix/1\n" + doc + "\n" + seq + "\n" + command + "\n" + (bind || "");
  };

  // The proof for the next request. `bind` is the part of the arguments the backend acts
  // on, so a page cannot swap it for another.
  var __mixProof = function (command, bind) {
    __mixSeq += 1;
    var text = __mixMessage(__mixDoc, __mixSeq, command, bind);
    return { doc: __mixDoc, seq: __mixSeq, mac: __mixHex(__mixHmac(__mixSecret, __mixBytes(text))) };
  };

  // Sends a command with its proof. Callers pass only what a person did (the combo, the
  // direction), never what it means: the backend decides that.
  var __mixSend = function (command, args, bind) {
    var tauri = window.__TAURI_INTERNALS__;
    if (!tauri || !tauri.invoke) return null;
    var payload = {};
    for (var key in args) payload[key] = args[key];
    payload.proof = __mixProof(command, bind);
    var pending = tauri.invoke(command, payload);
    if (pending && pending.catch) pending.catch(function () {});
    return pending;
  };
