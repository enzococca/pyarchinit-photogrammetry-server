// The browser's microphone and loudspeaker for Jarvis: PCM 16 bit mono at 24 kHz, sent and fetched in turns.
window.ppgVoice = (() => {
  let on = false, context, stream, node, heard = [], sources = [], at = 0;
  // on the page itself: Jarvis is started from panels that have no line of their own
  const say = text => {
    const line = document.createElement('div');
    line.className = 'voice-error';
    line.setAttribute('role', 'alert');
    line.textContent = text;
    document.body.appendChild(line);
    setTimeout(() => line.remove(), 12000);
  };
  const encode = bytes => { let s = ''; for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000)); return btoa(s); };
  function hush() { for (const s of sources) { try { s.stop(); } catch (e) {} } sources = []; at = 0; }
  function play(data) {
    const raw = atob(data), samples = new Float32Array(raw.length >> 1);
    for (let i = 0; i < samples.length; i++) {
      const v = raw.charCodeAt(2 * i) | (raw.charCodeAt(2 * i + 1) << 8);
      samples[i] = (v > 32767 ? v - 65536 : v) / 32768;
    }
    const buffer = context.createBuffer(1, samples.length, 24000);
    buffer.copyToChannel(samples, 0);
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    at = Math.max(at, context.currentTime);
    source.start(at);
    at += buffer.duration;
    sources.push(source);
    source.onended = () => { sources = sources.filter(s => s !== source); };
  }
  function stop() {
    on = false;
    hush();
    if (node) node.disconnect();
    if (stream) stream.getTracks().forEach(t => t.stop());
    if (context) context.close();
    node = stream = context = null;
    heard = [];
  }
  async function start(url) {
    if (on) return;
    on = true;
    try {
      if (!navigator.mediaDevices) throw new Error('serve una pagina https o locale');
      stream = await navigator.mediaDevices.getUserMedia({audio: {echoCancellation: true, noiseSuppression: true, channelCount: 1}});
      if (!on) return stop();
      context = new AudioContext({sampleRate: 24000});
      node = context.createScriptProcessor(2048, 1, 1);
      node.onaudioprocess = e => {
        const input = e.inputBuffer.getChannelData(0), out = new Int16Array(input.length);
        for (let i = 0; i < input.length; i++) out[i] = Math.max(-1, Math.min(1, input[i])) * 32767;
        heard.push(new Uint8Array(out.buffer));
      };
      context.createMediaStreamSource(stream).connect(node);
      node.connect(context.destination);
      while (on) {
        const pieces = heard.splice(0), all = new Uint8Array(pieces.reduce((n, p) => n + p.length, 0));
        pieces.reduce((n, p) => (all.set(p, n), n + p.length), 0);
        const response = await fetch(url, {method: 'POST', headers: {'content-type': 'application/json'}, body: JSON.stringify({op: 'voice', audio: encode(all)})});
        if (!response.ok || !on) break;
        const answer = await response.json();
        if (answer.clear) hush();
        if (answer.audio) play(answer.audio);
        if (!answer.on) break;
        await new Promise(r => setTimeout(r, 150));
      }
    } catch (error) {
      say('Microfono non disponibile: ' + error.message);
    }
    stop();
  }
  return {start, stop};
})();
