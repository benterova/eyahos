// Runs in YouTube pages before their own code. Reads and sends nothing.
(() => {
  const av1 = t => /av01/i.test(t || "");
  const mse = MediaSource.isTypeSupported.bind(MediaSource);
  MediaSource.isTypeSupported = t => !av1(t) && mse(t);
  const canPlay = HTMLMediaElement.prototype.canPlayType;
  HTMLMediaElement.prototype.canPlayType = function (t) { return av1(t) ? "" : canPlay.call(this, t); };
  const info = MediaCapabilities.prototype.decodingInfo;
  MediaCapabilities.prototype.decodingInfo = function (c) {
    return av1(c?.video?.contentType)
      ? Promise.resolve({ supported: false, smooth: false, powerEfficient: false })
      : info.call(this, c);
  };
})();
