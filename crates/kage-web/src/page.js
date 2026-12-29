((level, rate) => {
  'use strict'
  // Roda em toda página e quadro antes dos scripts dela: volume, velocidade e pausa do que ela tocar.
  const media = HTMLMediaElement.prototype
  const volume = Object.getOwnPropertyDescriptor(media, 'volume')
  const own = new WeakMap(), known = new Set(), contexts = new Set(), sped = new WeakSet()
  let resting = null

  const each = (refs, act) => refs.forEach(ref => { const it = ref.deref(); it ? act(it) : refs.delete(ref) })
  const meet = it => {
    if (!own.has(it)) { own.set(it, volume.get.call(it)); known.add(new WeakRef(it)) }
    volume.set.call(it, own.get(it) * level)
    if (it instanceof HTMLVideoElement && (rate !== 1 || sped.has(it))) { it.defaultPlaybackRate = it.playbackRate = rate; sped.add(it) }
  }
  const meetAll = () => { document.querySelectorAll('video, audio').forEach(meet); each(known, meet) }

  // A página continua dona do volume dela; o do Kage multiplica.
  Object.defineProperty(media, 'volume', {
    ...volume,
    get() { return own.get(this) ?? volume.get.call(this) },
    set(value) { volume.set.call(this, value); own.has(this) || known.add(new WeakRef(this)); own.set(this, +value); volume.set.call(this, value * level) },
  })
  const play = media.play
  media.play = function () { meet(this); return play.call(this) }
  for (const name of ['loadedmetadata', 'play']) addEventListener(name, e => e.target instanceof HTMLMediaElement && meet(e.target), true)

  // O som feito por script (Web Audio) passa por um volume nosso antes da saída.
  const gains = new WeakMap()
  const { connect, disconnect } = AudioNode.prototype
  const out = to => {
    if (!(to instanceof AudioDestinationNode && to.context instanceof AudioContext)) return to
    let gain = gains.get(to)
    if (!gain) {
      gain = new GainNode(to.context, { gain: level })
      connect.call(gain, to)
      gains.set(to, gain)
      contexts.add(new WeakRef(to.context))
    }
    return gain
  }
  AudioNode.prototype.connect = function (to, ...rest) { connect.call(this, out(to), ...rest); return to instanceof AudioNode ? to : undefined }
  AudioNode.prototype.disconnect = function (...to) { return disconnect.call(this, ...to.map(out)) }

  // O Kage mostra até 60 quadros por segundo; num monitor de 144 Hz a página desenharia mais que o dobro à toa.
  const ask = requestAnimationFrame, PERIOD = 1000 / 60
  let waiting = new Map(), running = new Map(), last = 0, asked = false, due = 0
  const frame = now => {
    if (now < due - 1) return ask(frame)
    due = Math.max(due + PERIOD, now + PERIOD / 3)
    asked = false
    running = waiting
    waiting = new Map()
    running.forEach(act => { try { act(now) } catch (e) { reportError(e) } })
  }
  window.requestAnimationFrame = act => { waiting.set(++last, act); if (!asked) { asked = true; ask(frame) } return last }
  window.cancelAnimationFrame = id => { waiting.delete(id); running.delete(id) }

  // Sem isto, uma página poderia abrir a janela de impressão.
  window.print = () => {}
  const command = Document.prototype.execCommand
  Document.prototype.execCommand = function (name, ...rest) { return `${name}`.toLowerCase() === 'print' ? false : command.call(this, name, ...rest) }

  addEventListener('kage-wallpaper', ({ detail }) => {
    if ('level' in detail) {
      ({ level, rate } = detail)
      meetAll()
      each(contexts, it => { gains.get(it.destination).gain.value = level })
    }
    if (detail.rest === true && !resting) {
      meetAll()
      resting = []
      each(known, it => { if (!it.paused) { it.pause(); resting.push(() => it.play().catch(() => {})) } })
      each(contexts, it => { if (it.state === 'running') { it.suspend(); resting.push(() => it.resume()) } })
    } else if (detail.rest === false && resting) {
      resting.forEach(wake => wake())
      resting = null
    }
  }, true)
})(__LEVEL__, __RATE__)
