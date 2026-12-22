;; Synthetic demonstration: returns the numeric observational input unchanged.
;; It does not represent an ADAS safety or vehicle control rule.
(module (func (export "evaluate") (param i32) (result i32) local.get 0))
