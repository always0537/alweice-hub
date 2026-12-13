// Whether this device is used mainly by touch, with no mouse pointer: phones and tablets
// (iPhone, iPad, Android phones and tablets; an iPad that calls itself a Mac too). Everything
// else, a touch laptop used with its keyboard included, is a computer. Read again on every call:
// nothing is cached and nothing listens for a change.
//
// The media query can be wrong both ways, and that is accepted (there is no manual switch): a
// Surface used as a tablet counts as a phone, and an iPad with a trackpad keyboard counts as a
// computer.
const QUERY = '(hover: none) and (pointer: coarse)'

/** Whether the device is used mainly by touch, without a mouse pointer. */
export function touchPrimary(): boolean {
  return window.matchMedia(QUERY).matches
}
