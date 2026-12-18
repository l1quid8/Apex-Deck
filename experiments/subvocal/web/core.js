// Mean eye, nose and mouth points from Auto-AVSR's MediaPipe 20words_mean_face.npy.
const reference = [[102.074,94.272], [156.361,93.578], [129.004,135.903], [129.313,157.823]]
const mean = points => points.reduce(([x,y], [u,v]) => [x + u/4, y + v/4], [0,0])
const [cx,cy] = mean(reference)

// Least-squares similarity transform. Smooth rotation and scale, but follow
// head translation immediately. Only the preview is mirrored.
export function alignment(points, previous) {
  const [x,y] = mean(points)
  let dot = 0, cross = 0, norm = 0
  for (let i = 0; i < 4; i++) {
    const dx = points[i][0] - x, dy = points[i][1] - y
    const u = reference[i][0] - cx, v = reference[i][1] - cy
    dot += dx*u + dy*v
    cross += dx*v - dy*u
    norm += dx*dx + dy*dy
  }
  if (!(norm > 0)) return null
  const a = previous ? previous.a * .75 + .25 * dot/norm : dot/norm
  const b = previous ? previous.b * .75 + .25 * cross/norm : cross/norm
  const mx = x + (points[3][0] - x) * .35 + (previous?.mouthX ?? points[3][0]-x) * .65
  const my = y + (points[3][1] - y) * .35 + (previous?.mouthY ?? points[3][1]-y) * .65
  return { a, b, mouthX: mx-x, mouthY: my-y, matrix: [a,b,-b,a,44-a*mx+b*my,44-b*mx-a*my] }
}

export function crop(ctx, video, transform) {
  // A rotated or off-center frame may cover only part of the crop.
  ctx.resetTransform()
  ctx.clearRect(0, 0, 88, 88)
  ctx.setTransform(...transform.matrix)
  ctx.drawImage(video, 0, 0, video.videoWidth, video.videoHeight)
  const pixels = ctx.getImageData(0, 0, 88, 88).data
  const gray = new Uint8Array(88*88)
  for (let i = 0; i < gray.length; i++) {
    gray[i] = Math.round(.299*pixels[i*4] + .587*pixels[i*4+1] + .114*pixels[i*4+2])
  }
  return gray
}

// Nearest captured frame on the model's 25 Hz clock, regardless of webcam fps.
export function sample(frames) {
  const count = Math.min(150, 1 + Math.round((frames.at(-1).time - frames[0].time)/40))
  const result = new Uint8Array(count*88*88)
  let j = 0
  for (let i = 0; i < count; i++) {
    const target = frames[0].time + i*40
    while (j+1 < frames.length && (frames[j].time + frames[j+1].time)/2 <= target) j++
    result.set(frames[j].pixels, i*88*88)
  }
  return result
}

export function decode(scores, tokens) {
  let text = '', previous = -1
  for (let start = 0; start < scores.length; start += tokens.length) {
    let best = 0
    for (let i = 1; i < tokens.length; i++) {
      if (scores[start+i] > scores[start+best]) best = i
    }
    if (best !== previous && best > 1 && best < tokens.length - 1) text += tokens[best]
    previous = best
  }
  return text.replaceAll('▁', ' ').trim()
}
