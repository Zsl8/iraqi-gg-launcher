// iraqi.gg — the original look. Every brand exports the same fields (see ../README in brands).
import './theme.css'
const SYMBOL = `<svg viewBox="134 57 756 910" fill="currentColor" aria-hidden="true"><path transform="matrix(1,0,0,-1,630.5905,135.39313)" d="M0 0C-2.952 5.111-8.406 8.26-14.308 8.26H-36.792V-317.028C-36.792-320.12-38.088-323.07-40.365-325.162L-148.925-424.893C-151.202-426.985-152.498-429.935-152.498-433.027V-821.274L249.372-431.817Z"/><path transform="matrix(1,0,0,-1,144.0374,456.78993)" d="M0 0 249.374-431.82C252.325-436.93 257.777-440.077 263.677-440.077H286.164V-114.789C286.164-111.697 287.46-108.747 289.737-106.655L398.297-6.924C400.574-4.832 401.87-1.882 401.87 1.21V389.457Z"/></svg>`
export default {
  id: 'iraqi',
  name: 'iraqi.gg',
  wordmark: 'IRAQI.GG',
  /** small logo in the title bar */
  icon: '<img src="/symbol-y.svg" alt="">',
  /** big artwork: store hero, login, required-update screen */
  mark: SYMBOL,
  /** placeholder art on game cards without a cover */
  cardMark: SYMBOL,
  slogan: 'Where<br>Iraq<br>plays.',
  team: 'the iraqi.gg team',
}
